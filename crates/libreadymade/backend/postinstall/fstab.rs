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
        let fstab = generate_fstab(&context.mounts).wrap_err("cannot generate fstab")?;
        std::fs::create_dir_all("/etc/").wrap_err("cannot create /etc/")?;
        std::fs::write("/etc/fstab", fstab).wrap_err("cannot write to /etc/fstab")?;
        Ok(())
    }
}

/// Generate a /etc/fstab file from the DDI partition types
///
/// # Errors
///
/// Returns an error if `/proc/mounts` cannot be read or parsed, a partition is not mounted, or
/// an entry cannot be generated.
pub fn generate_fstab(mounts: &Mounts) -> color_eyre::Result<String> {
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

    let mount_table =
        std::fs::read_to_string("/proc/mounts").wrap_err("cannot open /proc/mounts")?;

    for mount in partitions {
        tracing::trace!(?mount.partition, "Processing partition");

        // The source of an encrypted partition in the mount table is its mapper device, not the
        // LUKS container the mount refers to.
        let mapper = if mount.encryption_type.is_some() {
            let mapper_cache = crate::backend::mounts::MAPPER_CACHE.read();
            let mapper = mapper_cache
                .get(&format!("{}", mount.partition.display()))
                .ok_or_else(|| eyre!("{} has not been decrypted", mount.partition.display()))?
                .clone();
            drop(mapper_cache);
            Some(mapper)
        } else {
            None
        };

        let fstype = fstype_for(mount, mapper.as_deref(), &mount_table)?;
        let entry = fstab_entry(mount, &fstype)?;
        writeln!(&mut fstab, "{entry}").unwrap();
    }

    Ok(fstab)
}

/// Look up the filesystem type of `mount` in `mount_table`, the contents of `/proc/mounts`.
///
/// `mapper` is the decrypted device of an encrypted partition and replaces `mount.partition` as
/// the source to look for. Entries are matched by their source device because this runs inside
/// the chroot of the installed system: the mount points named there are the paths of the
/// deployment directory, for example `/tmp/xyz/ostree/deploy/default/deploy/abc.0`, whereas
/// `mount.mountpoint` holds the mount point of the installed system, for example `/`.
///
/// A partition can be mounted several times from the same device, which is how btrfs subvolumes
/// appear in the table. The root mount takes the entry with the shortest mount point of that
/// device, because every subvolume path has the deployment directory as its prefix. Any other
/// mount takes the entry whose mount point ends in that mount point, so `/home` matches
/// `/tmp/xyz/ostree/deploy/default/deploy/abc.0/home`.
///
/// # Errors
///
/// Returns an error if a line of the table cannot be parsed, or if the device of `mount` does not
/// appear in the table.
fn fstype_for(mount: &Mount, mapper: Option<&Path>, mount_table: &str) -> Result<String> {
    let device = mapper.unwrap_or(&mount.partition);
    let device = device.display().to_string();
    let mountpoint = mount.mountpoint.display().to_string();
    let wanted_suffix = mountpoint.trim_start_matches('/').to_owned();

    let mut best: Option<(usize, &str)> = None;
    for line in mount_table.lines() {
        let [source, table_mountpoint, fstype, ..] = line.split_whitespace().collect_vec()[..]
        else {
            bail!("Unexpected line in /proc/mounts: {line:?}");
        };
        if source != device {
            continue;
        }
        let matches = if wanted_suffix.is_empty() {
            true
        } else {
            table_mountpoint.ends_with(&format!("/{wanted_suffix}"))
        };
        if matches && best.is_none_or(|(len, _)| table_mountpoint.len() < len) {
            best = Some((table_mountpoint.len(), fstype));
        }
    }

    best.map(|(_, fstype)| fstype.to_owned())
        .ok_or_else(|| eyre!("{device} is not mounted, cannot determine its filesystem type"))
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

    #[test]
    fn generate_fstab_errors_on_a_mount_point_that_is_not_mounted() {
        let mounts = Mounts(vec![Mount::new(
            PathBuf::from("/dev/nonexistent-partition"),
            PathBuf::from("/readymade-test-not-mounted"),
            String::new(),
            None,
            None,
        )]);

        let err = generate_fstab(&mounts).unwrap_err();
        assert!(
            format!("{err:#}").contains("is not mounted"),
            "unexpected error: {err:#}"
        );
    }

    /// A mount table as seen from inside the chroot of a UEFI installation, whose root is the
    /// deployment directory of a temporary ostree deployment.
    const CHROOT_MOUNTS: &str = "\
proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0
tmpfs /tmp/.tmpA tmpfs rw,nosuid,nodev 0 0
/dev/vda4 /tmp/.tmpA/ostree/deploy/default/deploy/abc.0 btrfs rw,relatime,subvol=root 0 0
/dev/vda4 /tmp/.tmpA/ostree/deploy/default/deploy/abc.0/home btrfs rw,relatime,subvol=home 0 0
/dev/vda3 /tmp/.tmpA/ostree/deploy/default/deploy/abc.0/boot ext4 rw,relatime 0 0
/dev/vda2 /tmp/.tmpA/ostree/deploy/default/deploy/abc.0/boot/efi vfat rw,relatime 0 0
";

    fn mount(partition: &str, mountpoint: &str, encryption: Option<EncryptionOption>) -> Mount {
        Mount::new(
            PathBuf::from(partition),
            PathBuf::from(mountpoint),
            String::new(),
            encryption,
            None,
        )
    }

    #[test]
    fn the_filesystem_type_of_the_root_comes_from_the_device_in_the_chroot() {
        let root = mount("/dev/vda4", "/", None);
        assert_eq!(fstype_for(&root, None, CHROOT_MOUNTS).unwrap(), "btrfs");
    }

    #[test]
    fn the_filesystem_type_of_an_efi_partition_comes_from_the_device_in_the_chroot() {
        let efi = mount("/dev/vda2", "/boot/efi", None);
        assert_eq!(fstype_for(&efi, None, CHROOT_MOUNTS).unwrap(), "vfat");
    }

    #[test]
    fn an_encrypted_root_is_looked_up_under_its_mapper_device() {
        // The mount table names the decrypted device, never the LUKS container.
        const MOUNTS: &str = "\
/dev/mapper/root /tmp/.tmpA/ostree/deploy/default/deploy/abc.0 btrfs rw 0 0
";
        let root = mount("/dev/vda4", "/", Some(EncryptionOption::KeyFile));

        let fstype = fstype_for(&root, Some(Path::new("/dev/mapper/root")), MOUNTS).unwrap();
        assert_eq!(fstype, "btrfs");
    }

    #[test]
    fn an_encrypted_partition_without_a_mapper_device_is_an_error() {
        // `MAPPER_CACHE` holds no entry for this partition because nothing in this test opens it,
        // so its decrypted device is unknown and the filesystem type cannot be resolved.
        let mounts = Mounts(vec![mount(
            "/dev/nonexistent-encrypted-partition",
            "/",
            Some(EncryptionOption::KeyFile),
        )]);

        let err = generate_fstab(&mounts).unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("decrypted"), "unexpected error: {err}");
    }

    #[test]
    fn subvolumes_of_one_device_are_not_confused_with_each_other() {
        // `/` and `/home` are two subvolumes of `/dev/vda4`, so both appear in the table under
        // paths that differ only in their trailing component.
        let root = mount("/dev/vda4", "/", None);
        let home = mount("/dev/vda4", "/home", None);

        assert_eq!(fstype_for(&root, None, CHROOT_MOUNTS).unwrap(), "btrfs");
        assert_eq!(fstype_for(&home, None, CHROOT_MOUNTS).unwrap(), "btrfs");
    }

    #[test]
    fn a_device_missing_from_the_mount_table_is_an_error() {
        let data = mount("/dev/vda5", "/home", None);

        let err = fstype_for(&data, None, CHROOT_MOUNTS).unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("/dev/vda5"), "unexpected error: {err}");
        assert!(err.contains("not mounted"), "unexpected error: {err}");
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
        );

        let err = fstab_entry(&mount, "btrfs").unwrap_err();
        assert!(
            format!("{err:#}").contains("can't find uuid"),
            "unexpected error: {err:#}"
        );
    }
}
