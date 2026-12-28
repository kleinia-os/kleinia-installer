use repart::{
    Config, EncryptOption, FileSystem, Output, OutputPartition, PartTypeIdent, Partition,
};

use file_guard::Lock;
use std::{collections::BTreeMap, ffi::OsStr, process::Stdio};

use crate::{
    backend::{provisioners::disk::DiskProvisionerModule, util::fs::copy_dir},
    playbook::EncryptionConfig,
    prelude::*,
};

#[derive(Serialize, Deserialize, Debug)]
pub struct SystemdRepartData {
    pub configs: BTreeMap<String, Config>,
}

impl SystemdRepartData {
    #[must_use]
    pub const fn new(configs: BTreeMap<String, Config>) -> Self {
        Self { configs }
    }

    /// Read and parse every systemd-repart config file in `cfg_path`.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory or a file in it cannot be read, or a file is not a valid
    /// repart config.
    pub fn get_configs(cfg_path: &Path) -> Result<Self> {
        let mut configs = BTreeMap::new();
        // Read path
        for entry in std::fs::read_dir(cfg_path)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let file_config = std::fs::read_to_string(&path)?;

            // Parse the config
            let config: Config = serde_systemd_unit::from_str(&file_config)?;

            // Add to the list
            configs.insert(entry.file_name().to_string_lossy().into_owned(), config);
        }
        Ok(Self::new(configs))
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Repart {
    pub directory: PathBuf,
    pub copy_source: Option<PathBuf>,
}

/// Whether `partition` is a data partition that can be encrypted.
///
/// The ESP and the XBOOTLDR partition have to stay readable by the firmware and the bootloader,
/// and a partition without `Format=` (the BIOS-BOOT partition) carries no filesystem that
/// `systemd-repart` could encrypt, so neither takes `Encrypt=`.
pub(crate) const fn is_encryptable(partition: &Partition) -> bool {
    partition.format.is_some()
        && !matches!(
            partition.part_type,
            PartTypeIdent::Esp | PartTypeIdent::Xbootldr
        )
}

impl DiskProvisionerModule for Repart {
    fn run(&self, playbook: &crate::playbook::Playbook) -> Result<Mounts> {
        // Encryption is enabled by editing the repart definitions, which has to happen on a copy of
        // the template directory. The copy is also what the partitions are read back from, since
        // that is the directory `systemd-repart` was given.
        let layered_dir = playbook
            .encryption
            .as_ref()
            .map(|encryption| layer_configdir(&self.directory, encryption))
            .transpose()?;
        let cfgdir = layered_dir
            .as_ref()
            .map_or_else(|| self.directory.clone(), |dir| dir.path().to_owned());

        let repart_out = systemd_repart(
            &playbook.destination_disk,
            &cfgdir,
            playbook.encryption.is_some(),
            self.copy_source.as_deref(),
        )?;
        let repartcfg_export = SystemdRepartData::get_configs(&cfgdir)?;
        let mut configs = repartcfg_export.configs.into_iter().collect_vec();
        configs.sort_by_key(|(k, _)| k.clone());
        Ok(Mounts(
            configs
                .into_iter()
                .map(|(_, v)| v)
                .enumerate()
                .flat_map(
                    |(
                        i,
                        Config {
                            partition:
                                Partition {
                                    label,
                                    mount_point,
                                    encrypt,
                                    format,
                                    ..
                                },
                        },
                    )| {
                        let OutputPartition { node, .. } =
                            repart_out.partitions.get(i).expect("part doesn't exist");

                        mount_point.into_iter().filter_map(move |mount_point| {
                            if mount_point.is_empty() {
                                return None;
                            }
                            // If there's a colon, split it into two fields
                            // only the first colon is considered though, so if there are more than one, the rest are ignored
                            let mut parts = mount_point.splitn(2, ':');
                            let fst = parts.next()?.to_owned();
                            let snd = parts.next().map(std::borrow::ToOwned::to_owned);
                            Some(std::io::Result::Ok(Mount::new(
                                PathBuf::from(node),
                                PathBuf::from(fst),
                                snd.unwrap_or_default(),
                                match encrypt {
                                    EncryptOption::Off => None,
                                    EncryptOption::KeyFile => Some(EncryptionOption::KeyFile),
                                    EncryptOption::Tpm2 => Some(EncryptionOption::Tpm2),
                                    EncryptOption::KeyFileTpm2 => {
                                        Some(EncryptionOption::KeyFileTpm2)
                                    }
                                },
                                label.clone(),
                                format.map(FileSystem::as_str).map(ToOwned::to_owned),
                            )))
                        })
                    },
                )
                .try_collect()?,
        ))
    }
}

/// Copy the repart definitions in `dir` to a temporary directory and enable encryption on the data
/// partitions of the copy.
///
/// The temporary directory is removed when the returned guard is dropped, and the definitions in
/// `dir` are never written to.
///
/// # Errors
///
/// Returns an error if the directory cannot be copied or the encryption options cannot be applied.
fn layer_configdir(dir: &Path, encryption: &EncryptionConfig) -> Result<tempfile::TempDir> {
    let layered_dir = tempfile::tempdir()?;
    copy_dir(dir, layered_dir.path()).wrap_err("Failed to copy the repart definitions")?;
    enable_encryption(layered_dir.path(), encryption)?;
    Ok(layered_dir)
}

/// Add or replace `Encrypt=` in the `[Partition]` section of the repart definition `unit`, leaving
/// every other line of the definition as it is.
///
/// With `tpm` the partition is unlocked by the key file and additionally enrolled in the TPM2,
/// otherwise only by the key file.
///
/// # Errors
///
/// Returns an error if `unit` has no `[Partition]` section.
pub fn set_encrypt_to_file(unit: &str, tpm: bool) -> Result<String> {
    const SECTION: &str = "[Partition]";
    const KEY: &str = "Encrypt";
    const VALUE_KEYFILE: &str = "key-file";
    const VALUE_KEYFILE_TPM2: &str = "key-file+tpm2";

    let value = if tpm {
        VALUE_KEYFILE_TPM2
    } else {
        VALUE_KEYFILE
    };
    let lines = unit.split_inclusive('\n').collect_vec();
    let eol_of = |line: &str| {
        if line.ends_with("\r\n") {
            "\r\n"
        } else if line.ends_with('\n') {
            "\n"
        } else {
            ""
        }
    };

    let section = lines
        .iter()
        .position(|line| line.trim_end() == SECTION)
        .ok_or_else(|| eyre!("Repart definition has no {SECTION} section"))?;
    // The section ends at the next section header, or at the end of the definition.
    let section_end = lines
        .iter()
        .enumerate()
        .skip(section + 1)
        .find(|(_, line)| line.trim_start().starts_with('['))
        .map_or(lines.len(), |(i, _)| i);
    let existing_key = (section + 1..section_end).find(|&i| {
        lines
            .get(i)
            .and_then(|line| line.split_once('='))
            .is_some_and(|(key, _)| key.trim() == KEY)
    });

    let mut out = String::with_capacity(unit.len() + KEY.len() + value.len() + 2);
    for (i, line) in lines.iter().enumerate() {
        if existing_key == Some(i) {
            out.push_str(KEY);
            out.push('=');
            out.push_str(value);
            out.push_str(eol_of(line));
        } else if existing_key.is_none() && i == section {
            let eol = eol_of(line);
            out.push_str(line);
            if eol.is_empty() {
                out.push('\n');
            }
            out.push_str(KEY);
            out.push('=');
            out.push_str(value);
            out.push_str(if eol.is_empty() { "\n" } else { eol });
        } else {
            out.push_str(line);
        }
    }
    Ok(out)
}

/// Enable encryption on every data partition of the repart definitions in `dir`, rewriting them in
/// place.
///
/// Only definitions with a filesystem to encrypt are touched, which leaves the ESP, the XBOOTLDR
/// partition and the BIOS-BOOT partition alone.
///
/// # Errors
///
/// Returns an error if the directory or one of the definitions cannot be read, parsed or written.
pub fn enable_encryption(dir: &Path, encryption: &EncryptionConfig) -> Result<()> {
    let entries = std::fs::read_dir(dir)
        .wrap_err_with(|| format!("Failed to read the repart definitions in {}", dir.display()))?;
    for entry in entries {
        let path = entry?.path();
        if !path.is_file() {
            continue;
        }
        let unit = std::fs::read_to_string(&path)
            .wrap_err_with(|| format!("Failed to read {}", path.display()))?;
        let config: Config = serde_systemd_unit::from_str(&unit)
            .wrap_err_with(|| format!("Failed to parse {}", path.display()))?;
        if !is_encryptable(&config.partition) {
            continue;
        }
        let patched = set_encrypt_to_file(&unit, encryption.tpm)?;
        std::fs::write(&path, patched)
            .wrap_err_with(|| format!("Failed to write {}", path.display()))?;
    }
    Ok(())
}

fn systemd_repart(
    blockdev: &Path,
    cfgdir: &Path,
    use_keyfile: bool,
    copy_source: Option<&Path>,
) -> Result<Output> {
    let dry_run = std::env::var("READYMADE_DRY_RUN").map_or(cfg!(debug_assertions), |v| v == "1");
    tracing::debug!(?dry_run, "Running systemd-repart");
    let arg_keyfile = use_keyfile.then(crate::consts::luks_keyfile_path);
    if let Some(keyfile_path) = &arg_keyfile {
        tracing::debug!(
            "Using keyfile for systemd-repart: {}",
            keyfile_path.display()
        );
    }

    // Scope to ensure device and lock live long enough for the command
    let repart_cmd = {
        // We are locking the device so that repart doesn't fail due to device busy
        let mut device = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(blockdev)
            .context("Failed to open block device")?;
        let mut _lock = file_guard::lock(&mut device, Lock::Exclusive, 0, 1)?;

        // HACK: Disable whole-device TRIM to reduce wear on SSDs and formatting time
        // https://github.com/systemd/systemd/issues/32760
        // TODO: Turn off once systemd 259 lands
        // https://github.com/systemd/systemd/commit/29ee9c6fb7c75c421f887c8579c65eb04d4f634d
        let mut cmd = Command::new("systemd-repart");

        if let Some(copy_source) = copy_source {
            cmd.args(["--copy-source", copy_source.to_str().unwrap()]);
        }

        cmd.env("SYSTEMD_REPART_MKFS_OPTIONS_BTRFS", "--nodiscard")
            .args(["--dry-run", if dry_run { "yes" } else { "no" }])
            .args(["--definitions", cfgdir.to_str().unwrap()])
            .args(["--empty", "force", "--offline", "false", "--json", "pretty"])
            .args(
                arg_keyfile
                    .iter()
                    .flat_map(|path| [OsStr::new("--key-file"), path.as_os_str()]),
            )
            .arg(blockdev)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());

        tracing::debug!(?cmd, "Executing systemd-repart command");

        cmd.output().context("can't run systemd-repart")?
    };

    if !repart_cmd.status.success() {
        bail!(
            "systemd-repart errored with status code {:?}",
            repart_cmd.status.code()
        );
    }

    // todo: wait for systemd 256 or genfstab magic
    tracing::debug!("systemd-repart finished");
    Ok(serde_json::from_slice(&repart_cmd.stdout)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repart definitions Kleinia installs with, as shipped in
    /// `distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/`.
    const KLEINIA_DEFINITIONS: [(&str, &str); 4] = [
        (
            "10-biosboot.conf",
            include_str!(
                "../../../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/10-biosboot.conf"
            ),
        ),
        (
            "20-efi.conf",
            include_str!(
                "../../../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/20-efi.conf"
            ),
        ),
        (
            "45-boot.conf",
            include_str!(
                "../../../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/45-boot.conf"
            ),
        ),
        (
            "50-root.conf",
            include_str!(
                "../../../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/50-root.conf"
            ),
        ),
    ];

    fn encryption(tpm: bool) -> EncryptionConfig {
        EncryptionConfig {
            tpm,
            encryption_key: "not a real passphrase".to_owned(),
        }
    }

    fn write_definitions(dir: &Path) {
        for (name, contents) in KLEINIA_DEFINITIONS {
            std::fs::write(dir.join(name), contents).unwrap();
        }
    }

    #[test]
    fn set_encrypt_to_file_adds_encrypt_to_a_definition_without_one() {
        let unit = "[Partition]\nType=root\nFormat=btrfs\n";
        let patched = set_encrypt_to_file(unit, false).unwrap();

        assert_eq!(
            patched,
            "[Partition]\nEncrypt=key-file\nType=root\nFormat=btrfs\n"
        );
        let config: Config = serde_systemd_unit::from_str(&patched).unwrap();
        assert!(matches!(config.partition.encrypt, EncryptOption::KeyFile));
    }

    #[test]
    fn set_encrypt_to_file_adds_tpm2_to_the_key_file() {
        let unit = "[Partition]\nType=root\nFormat=btrfs\n";
        let patched = set_encrypt_to_file(unit, true).unwrap();

        assert_eq!(
            patched,
            "[Partition]\nEncrypt=key-file+tpm2\nType=root\nFormat=btrfs\n"
        );
        let config: Config = serde_systemd_unit::from_str(&patched).unwrap();
        assert!(matches!(
            config.partition.encrypt,
            EncryptOption::KeyFileTpm2
        ));
    }

    #[test]
    fn set_encrypt_to_file_replaces_an_existing_encrypt() {
        let unit = "[Partition]\nType=root\nEncrypt=tpm2\nFormat=btrfs\n";
        let patched = set_encrypt_to_file(unit, false).unwrap();

        assert_eq!(
            patched,
            "[Partition]\nType=root\nEncrypt=key-file\nFormat=btrfs\n"
        );
    }

    #[test]
    fn set_encrypt_to_file_rejects_a_definition_without_a_partition_section() {
        let err = set_encrypt_to_file("[Unit]\nDescription=nothing\n", false)
            .expect_err("a definition without a partition section was patched");
        assert!(
            err.to_string().contains("no [Partition] section"),
            "unexpected error: {err}"
        );
    }

    /// Enable encryption on a copy of the definitions with the given `tpm` setting, check that only
    /// the data partition was rewritten, and return the parsed root partition config.
    fn patched_root(tpm: bool, expected: &str) -> Config {
        let dir = tempfile::tempdir().unwrap();
        write_definitions(dir.path());

        enable_encryption(dir.path(), &encryption(tpm)).unwrap();

        for (name, original) in KLEINIA_DEFINITIONS {
            let patched = std::fs::read_to_string(dir.path().join(name)).unwrap();
            if name == "50-root.conf" {
                let expected =
                    original.replacen("[Partition]\n", &format!("[Partition]\n{expected}\n"), 1);
                assert_eq!(patched, expected, "{name} was not patched as expected");
            } else {
                assert_eq!(patched, original, "{name} was modified");
            }
        }

        let root = std::fs::read_to_string(dir.path().join("50-root.conf")).unwrap();
        serde_systemd_unit::from_str(&root).unwrap()
    }

    #[test]
    fn enable_encryption_keys_the_data_partition_with_the_key_file() {
        let config = patched_root(false, "Encrypt=key-file");
        assert!(matches!(config.partition.encrypt, EncryptOption::KeyFile));
    }

    #[test]
    fn enable_encryption_keys_the_data_partition_with_the_key_file_and_tpm2() {
        let config = patched_root(true, "Encrypt=key-file+tpm2");
        assert!(matches!(
            config.partition.encrypt,
            EncryptOption::KeyFileTpm2
        ));
    }

    #[test]
    fn layer_configdir_leaves_the_template_directory_untouched() {
        let templates = tempfile::tempdir().unwrap();
        write_definitions(templates.path());
        let root_before = std::fs::read_to_string(templates.path().join("50-root.conf")).unwrap();

        let layered_dir = layer_configdir(templates.path(), &encryption(true)).unwrap();

        for (name, original) in KLEINIA_DEFINITIONS {
            assert_eq!(
                std::fs::read_to_string(templates.path().join(name)).unwrap(),
                original,
                "{name} in the template directory was modified"
            );
        }
        assert_ne!(
            std::fs::read_to_string(layered_dir.path().join("50-root.conf")).unwrap(),
            root_before,
            "the copy was not patched"
        );
        let configs = SystemdRepartData::get_configs(layered_dir.path()).unwrap();
        assert!(matches!(
            configs
                .configs
                .get("50-root.conf")
                .expect("the layered directory holds 50-root.conf")
                .partition
                .encrypt,
            EncryptOption::KeyFileTpm2
        ));
    }
}
