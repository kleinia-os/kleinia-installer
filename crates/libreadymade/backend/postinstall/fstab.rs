use super::{Context, PostInstallModule};
use crate::prelude::*;
use color_eyre::Result;
use color_eyre::eyre::OptionExt;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Fstab;

impl PostInstallModule for Fstab {
    fn name(&self) -> &'static str {
        "Fstab"
    }

    fn run(&self, context: &Context) -> Result<()> {
        tracing::info!("Writing /etc/fstab...");
        let fstab = generate_fstab(&context.mounts, Path::new(BY_FSTYPE_DIR))
            .wrap_err("cannot generate fstab")?;
        std::fs::create_dir_all("/etc/").wrap_err("cannot create /etc/")?;
        std::fs::write("/etc/fstab", fstab).wrap_err("cannot write to /etc/fstab")?;
        Ok(())
    }
}

/// The directory udev links every block device into, below the name of the filesystem it carries.
const BY_FSTYPE_DIR: &str = "/dev/disk/by-fstype";

/// Generate a /etc/fstab file from the DDI partition types
///
/// The filesystem type of an entry is the one the disk provisioner read from the `Format=` of the
/// partition's repart definition ([`Mount::fstype`]); for an encrypted partition that is the type
/// of the filesystem inside the LUKS container. A mount that carries none, as a hand-made partition
/// layout can, takes the type from `by_fstype`, the directory udev keeps one subdirectory per
/// filesystem type in (see [`BY_FSTYPE_DIR`]).
///
/// A mount table is never consulted. This runs inside the chroot of the installed system, and
/// `/proc/mounts` there lists only the mounts that are reachable from the root of that chroot, under
/// the names they have from it. The root of the chroot is a directory inside a btrfs volume, so the
/// mount of that volume sits above the chroot root and does not appear in the table at all, neither
/// under the mount point `/` nor under its device; only the partitions that are bind mounted into
/// the deployment directory, such as `/boot` and the ESP, are visible. The type of the root
/// filesystem therefore cannot be read from there, which is why the declaration is what is used.
///
/// # Errors
///
/// Returns an error if a mount carries no filesystem type and its device is not linked under any
/// type in `by_fstype`, or if an entry cannot be generated.
pub fn generate_fstab(mounts: &Mounts, by_fstype: &Path) -> color_eyre::Result<String> {
    let mut fstab = String::new();

    let mut partitions = mounts.0.iter().collect_vec();
    // sort by mountpoint,
    // root goes first, then each subdirectory counting the slashes
    partitions.sort_by(|a, b| {
        let a_mnt = format!("{}", a.mountpoint.display());
        let b_mnt = format!("{}", b.mountpoint.display());
        // If either path is root (/), it should go first
        if a_mnt == "/" {
            std::cmp::Ordering::Less
        } else if b_mnt == "/" {
            std::cmp::Ordering::Greater
        } else {
            // Otherwise sort by number of slashes then alphabetically
            let a_slashes = a_mnt.chars().filter(|&c| c == '/').count();
            let b_slashes = b_mnt.chars().filter(|&c| c == '/').count();
            a_slashes.cmp(&b_slashes).then(a_mnt.cmp(&b_mnt))
        }
    });

    tracing::trace!(?partitions, "Sorted partitions");

    for mount in partitions {
        tracing::trace!(?mount.partition, "Processing partition");

        let fstype = match &mount.fstype {
            Some(fstype) => fstype.clone(),
            None => fstype_of_device(&mount.partition, by_fstype)?,
        };
        let entry = fstab_entry(mount, &fstype)?;
        writeln!(&mut fstab, "{entry}").unwrap();
    }

    Ok(fstab)
}

/// Look the filesystem type of `device` up in `by_fstype`.
///
/// udev links every block device below the name of the filesystem it carries, so the type is the
/// name of the directory whose link resolves to `device`. The links are followed instead of the
/// superblock being probed: that keeps the lookup independent of whether the filesystem is mounted,
/// and it works inside the installed system, whose `/dev` is the one of the live environment.
///
/// # Errors
///
/// Returns an error if `device` cannot be resolved, `by_fstype` cannot be read, or no link in it
/// points at `device`.
fn fstype_of_device(device: &Path, by_fstype: &Path) -> Result<String> {
    let resolved = device
        .canonicalize()
        .wrap_err_with(|| format!("cannot resolve the device {}", device.display()))?;

    let types = std::fs::read_dir(by_fstype)
        .wrap_err_with(|| format!("cannot read {}", by_fstype.display()))?;
    for fstype in types {
        let fstype = fstype?;
        for link in std::fs::read_dir(fstype.path())? {
            let link = link?;
            // A type link can dangle while its device is being removed, which only means that it is
            // not the one searched for.
            if link
                .path()
                .canonicalize()
                .is_ok_and(|target| target == resolved)
            {
                return Ok(fstype.file_name().to_string_lossy().into_owned());
            }
        }
    }

    Err(eyre!(
        "cannot determine the filesystem type of {}",
        device.display()
    ))
}

/// Generate an FS Table entry for the partition,
/// Returns a line for /etc/fstab
///
/// This will refer to the config file systemd-repart refers to.
///
/// # Errors
///
/// Returns an error if the UUID of the partition (or, for LUKS partitions, its decrypted mapper
/// device) cannot be found.
#[tracing::instrument]
pub fn fstab_entry(mount: &Mount, fstype: &str) -> color_eyre::Result<String> {
    const FALLBACK_FS: &str = "auto";
    const FALLBACK_OPTS: &str = "defaults";
    const FALLBACK_DUMP: i32 = 0;
    const FALLBACK_PASS: i32 = 2;

    tracing::trace!("Generating fstab entry");
    // get fs type
    let fs_fmt = fstype;

    // serialize fs into string, if it's not there, use the fallback
    // use serde::Serialize;
    let fs_fmt_str = serde_json::to_string(fs_fmt)
        .unwrap_or_else(|_| FALLBACK_FS.to_owned())
        .replace('"', "");

    // if we have no mount options, use the fallback
    let mount_opts = if mount.options.is_empty() {
        FALLBACK_OPTS
    } else {
        mount.options.as_str()
    };

    // let's get the UUID

    // let uuid = self.uuid.to_string();
    // Check if the disk is encrypted. `encryption_type` is what the disk provisioner read from the
    // repart definition's `Encrypt=` and what `Mount::mount` decided whether to open the partition
    // by, so it is the authoritative answer. This module runs inside the installed system, whose
    // image has no `cryptsetup`, so probing the partition with `cryptsetup isLuks` would fail the
    // installation on a system whose partitions were mounted just fine in the live environment.
    let is_encrypted = mount.encryption_type.is_some();
    let uuid_string = if is_encrypted {
        tracing::trace!("Partition is encrypted");
        // We're gonna do what's called a pro gamer move.
        // HACK: We will guess the UUID of the decrypted LUKS partition by:
        // - Guessing where the mapper device will be
        // - Finding the UUID of the mapper device by doing some symlink magic (thanks udev!)
        // - Using that UUID for the fstab entry

        // We're gonna be abusing the mapper cache, which should be populated by the time we get here

        let mapper_cache = crate::backend::mounts::MAPPER_CACHE.read();
        let mapper_path = mapper_cache
            .get(&format!("{}", mount.partition.display()))
            .ok_or_else(|| eyre!("{} has not been decrypted", mount.partition.display()))?;

        tracing::trace!(?mapper_path, "Guessed mapper path as this");

        // Thankfully, since we made lsblk-rs we can do this easily.
        let device = lsblk::BlockDevice::from_path(mapper_path)?;
        drop(mapper_cache);
        tracing::trace!(?device, "Found device from mapper path");
        let uuid = device
            .uuid
            .ok_or_eyre("Could not find UUID of decrypted device")?;

        // The mapper path should be a symlink to the /dev/dm-XX device

        // let dm = std::fs::read_link(&mapper_path)?;

        // tracing::trace!(?dm, "Found decrypted device");

        // let uuid = std::fs::read_dir("/dev/disk/by-uuid")?
        //     .find_map(|entry| {
        //         let entry = entry.ok()?;
        //         let path = entry.path();
        //         let link = std::fs::read_link(&path).ok()?;
        //         if link == dm {
        //             Some(path.file_name()?.to_string_lossy().to_string())
        //         } else {
        //             None
        //         }
        //     })
        //     .ok_or_eyre("Could not find UUID for decrypted device")?;

        // tracing::trace!(?uuid, "Found UUID for decrypted device!");

        format!("UUID={uuid}")
    } else {
        tracing::trace!("Partition is not encrypted, using repart's");
        format!(
            "UUID={}",
            lsblk::BlockDevice::from_path(&mount.partition)?
                .uuid
                .ok_or_eyre("can't find uuid of device")?
        )
    };

    // let's get the dump and pass values

    let dump = FALLBACK_DUMP; //todo: is there a config option for this?

    // We will be checking from filesystem type
    // or the root device it should be 1. For other partitions it should be 2, or 0 to disable checking.
    // If the root file system is btrfs or XFS, the fsck order should be set to 0 instead of 1.
    let pass = match fs_fmt {
        "btrfs" | "xfs" => 0,
        _ if mount.mountpoint == std::path::Path::new("/") => 1,
        _ => FALLBACK_PASS,
    };

    Ok(format!(
        "{uuid_string}\t{}\t{fs_fmt_str}\t{mount_opts}\t{dump}\t{pass}",
        mount.mountpoint.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mount(partition: &str, mountpoint: &str, encryption: Option<EncryptionOption>) -> Mount {
        Mount::new(
            PathBuf::from(partition),
            PathBuf::from(mountpoint),
            String::new(),
            encryption,
            None,
            None,
        )
    }

    /// A file standing in for a block device, so that a lookup only has paths to work with.
    fn fake_device(dir: &Path, name: &str) -> PathBuf {
        let device = dir.join(name);
        std::fs::write(&device, "").unwrap();
        device
    }

    /// The directory of type links of a test, as in `/dev/disk/by-fstype`.
    fn type_links(dir: &Path) -> PathBuf {
        let by_fstype = dir.join("by-fstype");
        std::fs::create_dir_all(&by_fstype).unwrap();
        by_fstype
    }

    /// Link `<by_fstype>/<fstype>/<name>` to `device`, the layout udev keeps for a device.
    fn link_type(by_fstype: &Path, fstype: &str, name: &str, device: &Path) {
        let type_dir = by_fstype.join(fstype);
        std::fs::create_dir_all(&type_dir).unwrap();
        std::os::unix::fs::symlink(device, type_dir.join(name)).unwrap();
    }

    #[test]
    fn the_filesystem_type_of_a_device_is_the_name_of_its_type_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = fake_device(dir.path(), "vda4");
        let boot = fake_device(dir.path(), "vda3");
        let by_fstype = type_links(dir.path());
        link_type(&by_fstype, "btrfs", "vda4", &root);
        link_type(&by_fstype, "ext4", "vda3", &boot);

        assert_eq!(fstype_of_device(&root, &by_fstype).unwrap(), "btrfs");
        assert_eq!(fstype_of_device(&boot, &by_fstype).unwrap(), "ext4");
    }

    #[test]
    fn a_device_without_a_type_link_has_no_filesystem_type_to_find() {
        let dir = tempfile::tempdir().unwrap();
        let root = fake_device(dir.path(), "vda4");
        let boot = fake_device(dir.path(), "vda3");
        let by_fstype = type_links(dir.path());
        link_type(&by_fstype, "ext4", "vda3", &boot);

        let err = fstype_of_device(&root, &by_fstype).unwrap_err();
        let err = format!("{err:#}");
        assert!(
            err.contains("cannot determine the filesystem type of"),
            "unexpected error: {err}"
        );
        assert!(
            err.contains("vda4"),
            "the error does not name the device: {err}"
        );
    }

    #[test]
    fn generate_fstab_takes_a_declared_filesystem_type_without_looking_it_up() {
        // `/dev/null` is a device lsblk accepts but has no UUID, so writing the entry fails on the
        // UUID. The type is declared, so the directory of type links, which does not exist here, is
        // never read: had the type been looked up, the error would complain about that instead.
        let mut root = mount("/dev/null", "/", None);
        root.fstype = Some("btrfs".to_owned());
        let mounts = Mounts(vec![root]);

        let err = generate_fstab(&mounts, Path::new("/nonexistent/readymade-test-by-fstype"))
            .unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("can't find uuid"), "unexpected error: {err}");
    }

    #[test]
    fn generate_fstab_takes_the_type_of_an_undeclared_mount_from_the_type_links() {
        // The mount declares no type, so the type comes from the links. The entry then fails on the
        // missing UUID of `/dev/null`, which means the lookup found the type.
        let mounts = Mounts(vec![mount("/dev/null", "/", None)]);
        let dir = tempfile::tempdir().unwrap();
        let by_fstype = type_links(dir.path());
        link_type(&by_fstype, "btrfs", "null", Path::new("/dev/null"));

        let err = generate_fstab(&mounts, &by_fstype).unwrap_err();
        assert!(
            format!("{err:#}").contains("can't find uuid"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn generate_fstab_errors_on_a_partition_without_a_filesystem_type() {
        let dir = tempfile::tempdir().unwrap();
        let data = fake_device(dir.path(), "vda5");
        let mounts = Mounts(vec![mount(&data.display().to_string(), "/home", None)]);
        let by_fstype = type_links(dir.path());

        let err = generate_fstab(&mounts, &by_fstype).unwrap_err();
        let err = format!("{err:#}");
        assert!(
            err.contains("cannot determine the filesystem type of"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn an_encrypted_partition_without_a_mapper_device_is_an_error() {
        // `MAPPER_CACHE` holds no entry for this partition because nothing in this test opens it,
        // so its decrypted device is unknown and its entry cannot be written.
        let mut root = mount(
            "/dev/nonexistent-encrypted-partition",
            "/",
            Some(EncryptionOption::KeyFile),
        );
        root.fstype = Some("btrfs".to_owned());
        let mounts = Mounts(vec![root]);
        let dir = tempfile::tempdir().unwrap();

        let err = generate_fstab(&mounts, dir.path()).unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("decrypted"), "unexpected error: {err}");
    }

    #[test]
    fn an_encrypted_partition_must_have_been_decrypted_before_its_entry_is_written() {
        // A mount that claims to be encrypted, but whose partition was never opened, so there is
        // no mapper device to take the UUID from. `MAPPER_CACHE` is empty of this partition because
        // nothing in this test opens it.
        let mount = Mount::new(
            PathBuf::from("/dev/nonexistent-encrypted-partition"),
            PathBuf::from("/"),
            String::new(),
            Some(EncryptionOption::KeyFile),
            Some("root".to_owned()),
            Some("btrfs".to_owned()),
        );

        let err = fstab_entry(&mount, "btrfs").unwrap_err();
        assert!(
            format!("{err:#}").contains("has not been decrypted"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn an_unencrypted_partition_is_resolved_without_running_anything() {
        // `/dev/null` canonicalizes to a path lsblk accepts, but it is not a block device and has
        // no UUID, so the entry fails on the missing UUID rather than reaching for `cryptsetup`,
        // which is absent inside the installed system this runs in.
        let mount = Mount::new(
            PathBuf::from("/dev/null"),
            PathBuf::from("/"),
            String::new(),
            None,
            Some("root".to_owned()),
            Some("btrfs".to_owned()),
        );

        let err = fstab_entry(&mount, "btrfs").unwrap_err();
        assert!(
            format!("{err:#}").contains("can't find uuid"),
            "unexpected error: {err:#}"
        );
    }
}
