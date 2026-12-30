use crate::prelude::*;

use std::{
    cell::OnceCell,
    fmt::Write,
    fs::create_dir_all,
    path::{Component, Path, PathBuf},
    str::FromStr,
    sync::Arc,
};

use gpt::partition_types;
use nix::mount::umount;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum EncryptionOption {
    // TODO: document
    KeyFile,
    Tpm2,
    KeyFileTpm2,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mount {
    /// Path to partition
    pub partition: PathBuf,
    /// Path to mountpoint
    pub mountpoint: PathBuf,
    /// Raw text `mountopts`
    pub options: String,
    /// Encryption type of the partition, if any
    pub encryption_type: Option<EncryptionOption>,
    /// Label of the partition
    pub label: Option<String>,
    /// Filesystem type of the partition (`btrfs`, `ext4`, `vfat`, …), or `None` if it is not known.
    ///
    /// The disk provisioner fills this in from the `Format=` of the partition's repart definition.
    /// A custom partition layout can leave it out, and `Playbook::setup_system` then probes the
    /// device with `lsblk` in the live environment before it enters the chroot, where the type
    /// cannot be determined any more.
    #[serde(default)]
    pub fstype: Option<String>,
    /// GPT Partition type (assume we only support GPT)
    // TODO: make this a method? / private
    #[serde(skip)]
    gpt_type: OnceCell<gpt::partition_types::Type>,
}

impl Mount {
    #[must_use]
    pub fn new(
        partition: PathBuf,
        mountpoint: PathBuf,
        options: String,
        encryption_type: Option<EncryptionOption>,
        label: Option<String>,
        fstype: Option<String>,
    ) -> Self {
        Self {
            partition,
            mountpoint,
            options,
            encryption_type,
            label,
            fstype,
            gpt_type: OnceCell::default(),
        }
    }

    /// This mount with `fstype` declared as its filesystem type.
    #[must_use]
    pub fn with_fstype<F: Into<String>>(mut self, fstype: F) -> Self {
        self.fstype = Some(fstype.into());
        self
    }

    fn mount(&self, root: &Path, passphrase: Option<&str>) -> Result<()> {
        create_dir_all(root)?;

        let target = (self.mountpoint.strip_prefix("/")).unwrap_or(&self.mountpoint);

        tracing::info!(?root, "Mounting {:?} to {target:?}", self.partition);

        let target = root.join(target);
        create_dir_all(&target)?;

        let source = if self.encryption_type.is_some() {
            let label =
                generate_unique_mapper_label(format!("{}", self.mountpoint.display()).as_str());
            &luks_decrypt(
                format!("{}", self.partition.display()).as_str(),
                passphrase.unwrap(),
                &label,
            )?
        } else {
            &self.partition
        };

        // Use mount(8) instead of sys_mount for better filesystem auto-detection
        let target_str = target.to_str().unwrap_or_default();
        let source_str = source.to_str().unwrap_or_default();
        let mount_output = if self.options.is_empty() {
            std::process::Command::new("mount")
                .arg(source_str)
                .arg(target_str)
                .output()
        } else {
            std::process::Command::new("mount")
                .arg("-o")
                .arg(&self.options)
                .arg(source_str)
                .arg(target_str)
                .output()
        };
        match mount_output {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr);
                return Err(eyre!(
                    "mount {:?} -> {:?} failed: {} (options: {:?})",
                    source_str,
                    target_str,
                    stderr,
                    self.options
                ));
            }
            Err(e) => return Err(eyre!("failed to spawn mount: {}", e)),
        }

        Ok(())
    }

    /// Unmount this target from under `root`.
    ///
    /// # Errors
    ///
    /// Returns an error if the unmount fails.
    pub fn umount(&self, root: &Path) -> std::io::Result<()> {
        // sanitize target path
        let target = (self.mountpoint.strip_prefix("/")).unwrap_or(&self.mountpoint);
        let target = root.join(target);

        umount(&target)?;
        Ok(())
    }

    /// Get the GPT partition type of this mount's partition, reading it from disk on first use.
    ///
    /// # Panics
    ///
    /// Panics if the partition, its parent disk or its GPT entry cannot be found or read.
    pub fn get_gpt_type(&self) -> gpt::partition_types::Type {
        self.gpt_type
            .get_or_init(|| {
                let part = lsblk::BlockDevice::from_path(&self.partition).unwrap();
                let parent = format!("/dev/{}", part.disk_name().unwrap());

                let partitions = gpt::disk::read_disk(&parent).unwrap();
                let partitions = partitions.partitions();

                let partition = partitions
                    .values()
                    .find(|p| {
                        Some(p.part_guid)
                            == part.partuuid.as_ref().map(|u| Uuid::from_str(u).unwrap())
                    })
                    .expect("cannot find partition that is supposed to exist");

                partition.part_type_guid.clone()
            })
            .clone()
    }
}

pub struct MapperCache {
    cache: std::collections::HashMap<String, PathBuf>,
}

impl MapperCache {
    fn new() -> Self {
        Self {
            cache: std::collections::HashMap::new(),
        }
    }

    pub(crate) fn get(&self, node: &str) -> Option<&PathBuf> {
        self.cache.get(node)
    }

    pub(crate) fn insert(&mut self, node: String, path: PathBuf) {
        self.cache.insert(node, path);
    }

    pub(crate) fn remove(&mut self, node: &str) -> Option<PathBuf> {
        self.cache.remove(node)
    }
}
/// Close the LUKS mapper device `mapper`.
///
/// # Errors
///
/// Returns an error if `cryptsetup close` fails to run or exits unsuccessfully.
pub fn cryptsetup_close(mapper: &str) -> Result<(), color_eyre::eyre::Error> {
    let cmd = std::process::Command::new("cryptsetup")
        .arg("close")
        .arg(mapper)
        .output()?;
    if !cmd.status.success() {
        color_eyre::eyre::bail!(
            "cryptsetup failed: {}",
            String::from_utf8_lossy(&cmd.stderr)
        );
    }
    Ok(())
}

/// Close each of the mapper devices in `mappers`, named by the file name of their path, with the
/// `cryptsetup` binary at `cryptsetup`.
///
/// A mapper that cannot be closed is logged and the remaining ones are still closed: the caller
/// runs this while releasing the targets once the installation ended, and the outcome of the
/// installation is what it reports, so closing the mapper of a partition that is not open any more
/// is not a reason to skip the others.
pub(crate) fn close_mappers_with(cryptsetup: &Path, mappers: &[PathBuf]) {
    for mapper in mappers {
        let Some(name) = mapper.file_name().and_then(|name| name.to_str()) else {
            tracing::warn!("Cannot derive the mapper name from {}", mapper.display());
            continue;
        };
        match std::process::Command::new(cryptsetup)
            .args(["close", name])
            .status()
        {
            Ok(status) if status.success() => {
                tracing::info!("Closed the LUKS mapper {name}");
            }
            Ok(status) => {
                tracing::warn!(
                    "`{} close {name}` failed with {:?}",
                    cryptsetup.display(),
                    status.code()
                );
            }
            Err(e) => {
                tracing::warn!("Failed to run `{} close {name}`: {e}", cryptsetup.display());
            }
        }
    }
}

// global cache, so we can clean up these devices later
pub static MAPPER_CACHE: std::sync::LazyLock<parking_lot::RwLock<Arc<MapperCache>>> =
    std::sync::LazyLock::new(|| parking_lot::RwLock::new(Arc::new(MapperCache::new())));

/// Serializes the tests that touch [`MAPPER_CACHE`].
///
/// The cache is process-wide, while `cargo test` runs the tests of a crate as threads of one
/// process: a test that inserts a mapper, or that takes one out again, is then observed by a test
/// that expects the cache to hold no entry for its own device and fails for an unrelated reason.
#[cfg(test)]
pub(crate) static MAPPER_CACHE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Take [`MAPPER_CACHE_LOCK`] for a test.
///
/// A test that panicked while holding the lock poisons it. The lock only serializes the tests
/// against each other, which they still have to be after such a panic, so the poison is taken as
/// a lock.
#[cfg(test)]
pub(crate) fn lock_mapper_cache() -> std::sync::MutexGuard<'static, ()> {
    MAPPER_CACHE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Open the LUKS partition `node` as `/dev/mapper/{label}` and return the mapper path.
///
/// Opened devices are cached in [`MAPPER_CACHE`], so decrypting the same node again returns the
/// existing mapper path.
///
/// # Errors
///
/// Returns an error if the key file cannot be written, or `cryptsetup open` fails.
///
/// # Panics
///
/// Panics if the [`MAPPER_CACHE`] `Arc` has been cloned, as it can then not be mutated.
pub fn luks_decrypt(node: &str, passphrase: &str, label: &str) -> color_eyre::Result<PathBuf> {
    // Check cache first
    if let Some(path) = MAPPER_CACHE.read().get(node) {
        return Ok(path.clone());
    }

    let mut key_file = tempfile::NamedTempFile::new()?;
    std::io::Write::write_all(&mut key_file, passphrase.as_bytes())
        .wrap_err("cannot write to key file")?;
    // i guess to_container now also needs to accept an Option<String> for the passphrase
    let cmd = std::process::Command::new("cryptsetup")
        .args(["open", node, label, "--batch-mode", "--key-file"])
        .arg(key_file.path())
        .output()?;

    if !cmd.status.success() {
        color_eyre::eyre::bail!(
            "cryptsetup failed: {}",
            String::from_utf8_lossy(&cmd.stderr)
        );
    }

    let mapper = PathBuf::from(format!("/dev/mapper/{label}"));
    tracing::info!(partition = node, ?label, "Opened the LUKS partition");

    // Add to cache
    Arc::get_mut(&mut *MAPPER_CACHE.write())
        .unwrap()
        .insert(node.to_owned(), mapper.clone());

    Ok(mapper)
}

#[must_use]
pub fn generate_unique_mapper_label(mntpoint: &str) -> String {
    let mut label = {
        if mntpoint == "/" {
            "root".to_owned()
        } else {
            mntpoint.trim_start_matches('/').replace('/', "-")
        }
    };

    // Check if mapper device already exists and append counter if needed
    let mut counter = 0;
    let base_label = label.clone();
    while std::path::Path::new(&format!("/dev/mapper/{label}")).exists() {
        counter += 1;
        label = format!("{base_label}-{counter}");
    }
    label
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
pub struct Mounts(pub Vec<Mount>);

impl Mounts {
    //? https://github.com/FyraLabs/tiffin/blob/3d09faf3127f644fbd441af78d039b1acaba5847/src/lib.rs#L117C1-L130C6
    /// Sort mounts by mountpoint and depth
    /// Closer to root, and root is first
    /// everything else is either sorted by depth, or alphabetically
    pub fn sort_mounts(&mut self) {
        self.0.sort_by(|a, b| {
            match (
                a.mountpoint.components().count(),
                b.mountpoint.components().count(),
            ) {
                (1, _) if a.mountpoint.components().next() == Some(Component::RootDir) => {
                    std::cmp::Ordering::Less
                } // root dir
                (_, 1) if b.mountpoint.components().next() == Some(Component::RootDir) => {
                    std::cmp::Ordering::Greater
                } // root dir
                (x, y) if x == y => a.mountpoint.cmp(&b.mountpoint),
                (x, y) => x.cmp(&y),
            }
        });
    }

    /// Mount all the targets in the specified order.
    ///
    /// # Errors
    ///
    /// Returns an error if any target fails to be created, decrypted or mounted.
    pub fn mount_all(&self, root: &Path, passphrase: Option<&str>) -> Result<()> {
        self.0.iter().try_for_each(|m| m.mount(root, passphrase))
    }

    /// Unmount all the targets in reverse.
    ///
    /// # Errors
    ///
    /// Returns an error if any target fails to unmount.
    pub fn umount_all(&self, root: &Path) -> std::io::Result<()> {
        self.0.iter().rev().try_for_each(|m| m.umount(root))
    }

    /// Get the ESP partition if it exists
    ///
    /// This is a convenience function for getting the ESP partition, which we can then use for creating
    /// the boot stub later on
    ///
    /// # Panics
    ///
    /// See [`Mount::get_gpt_type`].
    #[must_use]
    pub fn get_esp_partition(&self) -> std::option::Option<&Mount> {
        self.0
            .iter()
            .find(|part| part.get_gpt_type() == partition_types::EFI)
    }

    /// Get the XBOOTLDR partition if it exists
    ///
    /// # Panics
    ///
    /// See [`Mount::get_gpt_type`].
    #[must_use]
    pub fn get_xbootldr_partition(&self) -> std::option::Option<&Mount> {
        self.0.iter().find(|part| {
            part.get_gpt_type()
                == partition_types::Type::from(
                    Uuid::from_str("bc13c2ff-59e6-4262-a352-b275fd6f7172").unwrap(),
                )
        })
    }

    #[must_use]
    pub fn get_boot_partition(&self) -> std::option::Option<&Mount> {
        self.0
            .iter()
            .find(|part| part.mountpoint == Path::new("/boot"))
    }

    #[must_use]
    pub fn get_root_partition(&self) -> std::option::Option<&Mount> {
        self.0.iter().find(|part| part.mountpoint == Path::new("/"))
    }
}

/// Wrapper struct for encryption data, so we don't have to pass around multiple
/// arguments
#[derive(Debug, Default, serde::Serialize, serde::Deserialize, Clone)]
pub struct CryptData {
    /// Contents of /etc/crypttab
    pub crypttab: String,

    /// Extra cmdline options for the kernel
    pub cmdline_opts: Vec<String>,
    pub tpm: bool,
}

fn cryptsetup_luks_uuid(node: &Path) -> Result<String, color_eyre::eyre::Error> {
    let cmd = Command::new("cryptsetup")
        .arg("luksUUID")
        .arg(node)
        .output()?;
    if !cmd.status.success() {
        color_eyre::eyre::bail!(
            "cryptsetup failed: {}",
            String::from_utf8_lossy(&cmd.stderr)
        );
    }
    Ok(String::from_utf8_lossy(&cmd.stdout).trim().to_owned())
}

/// Generate the crypttab and kernel cmdline options for the LUKS partitions in `mounts`, or
/// `None` if there are none.
///
/// A partition is LUKS when its [`Mount::encryption_type`] is set, which is what the disk
/// provisioner read from the repart definition's `Encrypt=` and what [`Mount::mount`] decides
/// whether to open the partition by. The partition is never probed for LUKS headers:
/// `cryptsetup isLuks` would have to run inside the installed system, whose image does not have
/// `cryptsetup` installed, while the live environment that mounts the partitions does.
///
/// # Errors
///
/// Returns an error if a LUKS partition's UUID cannot be determined, a LUKS partition has no
/// label, or writing the crypttab entries fails.
pub fn generate_cryptdata(mounts: &Mounts) -> Result<Option<CryptData>, color_eyre::eyre::Error> {
    let luks_partitions = mounts
        .0
        .iter()
        .filter(|part| part.encryption_type.is_some())
        .collect_vec();
    if luks_partitions.is_empty() {
        return Ok(None);
    }
    Ok(Some(cryptdata_for(&luks_partitions)?))
}

/// Build the crypttab and kernel command line options for `partitions`, all of which must be LUKS
/// partitions.
///
/// # Errors
///
/// Returns an error if a partition has no label, its UUID cannot be determined, or writing the
/// crypttab entries fails.
fn cryptdata_for(partitions: &[&Mount]) -> Result<CryptData> {
    // NOTE: https://www.man7.org/linux/man-pages/man5/crypttab.5.html
    let mut crypttab = String::new();
    let mut cmdline_opts = vec![];

    let mut is_tpm = false;

    for part in partitions {
        // The label is what the LUKS mapper device and the `rd.luks.name=` kernel argument are
        // named after, so an unlabelled partition would install a system that cannot be unlocked.
        let label = part.label.as_deref().ok_or_eyre(format!(
            "The LUKS partition {} has no Label= in its repart definition",
            part.partition.display()
        ))?;
        let uuid = cryptsetup_luks_uuid(&part.partition).wrap_err_with(|| {
            format!(
                "Failed to get the LUKS UUID of {}",
                part.partition.display()
            )
        })?;

        let mut extra_opts = String::new();

        let part_uses_tpm: bool = {
            matches!(
                part.encryption_type,
                Some(EncryptionOption::KeyFileTpm2 | EncryptionOption::Tpm2)
            )
        };

        if part_uses_tpm {
            is_tpm = true;
            extra_opts.push_str("tpm2-device=auto,");
        }

        writeln!(
            &mut crypttab,
            "{label}\tUUID={uuid}\tnone\t{extra_opts}luks,discard"
        )?;

        cmdline_opts.push(format!("rd.luks.name={uuid}={label}"));
    }

    if is_tpm {
        cmdline_opts.push("rd.luks.options=tpm2-device=auto".to_owned());
    }

    Ok(CryptData {
        crypttab,
        cmdline_opts,
        tpm: is_tpm,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_cryptdata_is_none_without_an_encrypted_partition() {
        let mounts = Mounts(vec![
            Mount::new(
                PathBuf::from("/dev/nonexistent-plain-root"),
                PathBuf::from("/"),
                String::new(),
                None,
                Some("root".to_owned()),
                Some("btrfs".to_owned()),
            ),
            Mount::new(
                PathBuf::from("/dev/nonexistent-plain-boot"),
                PathBuf::from("/boot"),
                String::new(),
                None,
                Some("boot".to_owned()),
                Some("ext4".to_owned()),
            ),
        ]);

        assert!(generate_cryptdata(&mounts).unwrap().is_none());
    }

    #[test]
    fn generate_cryptdata_covers_exactly_the_encrypted_partitions() {
        let mounts = Mounts(vec![
            Mount::new(
                PathBuf::from("/dev/nonexistent-plain-boot"),
                PathBuf::from("/boot"),
                String::new(),
                None,
                Some("boot".to_owned()),
                Some("ext4".to_owned()),
            ),
            Mount::new(
                PathBuf::from("/dev/nonexistent-luks-root"),
                PathBuf::from("/"),
                String::new(),
                Some(EncryptionOption::KeyFile),
                Some("root".to_owned()),
                Some("btrfs".to_owned()),
            ),
        ]);

        // The encrypted partition is picked up, and reading its LUKS UUID is what fails here: the
        // path is not an existing device. Nothing else about the unencrypted partition is looked
        // at, so the error can only name the encrypted one.
        let err = generate_cryptdata(&mounts).unwrap_err();
        let err = format!("{err:#}");
        assert!(
            err.contains("Failed to get the LUKS UUID"),
            "unexpected error: {err}"
        );
        assert!(
            err.contains("/dev/nonexistent-luks-root"),
            "the error does not name the encrypted partition: {err}"
        );
        assert!(
            !err.contains("/dev/nonexistent-plain-boot"),
            "the unencrypted partition was treated as LUKS: {err}"
        );
    }

    #[test]
    fn close_mappers_with_does_not_fail_on_a_missing_cryptsetup() {
        // Best effort: the installation has ended and the caller reports its outcome, so an
        // unavailable `cryptsetup` is only logged here.
        let _cache = lock_mapper_cache();
        close_mappers_with(
            Path::new("/nonexistent/cryptsetup"),
            &[PathBuf::from("/dev/mapper/root")],
        );
    }

    #[test]
    fn close_mappers_with_closes_every_mapper_by_its_name() {
        use std::os::unix::fs::PermissionsExt as _;

        let _cache = lock_mapper_cache();
        let dir = tempfile::tempdir().unwrap();
        let closed = dir.path().join("closed");
        let cryptsetup = dir.path().join("cryptsetup");
        std::fs::write(
            &cryptsetup,
            format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n", closed.display()),
        )
        .unwrap();
        std::fs::set_permissions(&cryptsetup, std::fs::Permissions::from_mode(0o755)).unwrap();

        close_mappers_with(
            &cryptsetup,
            &[
                PathBuf::from("/dev/mapper/root"),
                PathBuf::from("/dev/mapper/var-data"),
            ],
        );

        assert_eq!(
            std::fs::read_to_string(&closed).unwrap(),
            "close root\nclose var-data\n"
        );
    }

    #[test]
    fn generate_cryptdata_rejects_a_luks_partition_without_a_label() {
        let mount = Mount::new(
            PathBuf::from("/dev/nonexistent-luks-partition"),
            PathBuf::from("/"),
            String::new(),
            Some(EncryptionOption::KeyFile),
            None,
            Some("btrfs".to_owned()),
        );

        let err = cryptdata_for(&[&mount]).unwrap_err();
        assert!(
            format!("{err:#}").contains("has no Label="),
            "unexpected error: {err:#}"
        );
    }
}
