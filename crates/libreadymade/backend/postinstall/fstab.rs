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
        // This runs inside the chroot of the installed system, so its root is `/`.
        let fstab =
            generate_fstab(&context.mounts, Path::new("/")).wrap_err("cannot generate fstab")?;
        std::fs::create_dir_all("/etc/").wrap_err("cannot create /etc/")?;
        std::fs::write("/etc/fstab", fstab).wrap_err("cannot write to /etc/fstab")?;
        Ok(())
    }
}

/// Whether `root` is the tree of an ostree (or bootc) deployment.
///
/// A deployment of that kind carries the composefs marker `.ostree.cfs` at its root, and the
/// ostree tools of its image at `/usr/lib/ostree`. Either one is enough to recognise it.
#[must_use]
pub fn is_ostree_deployment(root: &Path) -> bool {
    // `symlink_metadata` rather than `exists`, so that a symlink which points outside of what is
    // reachable from here still counts; the paths are markers, not something to read through.
    std::fs::symlink_metadata(root.join(".ostree.cfs")).is_ok()
        || std::fs::symlink_metadata(root.join("usr/lib/ostree")).is_ok()
}

/// Generate a /etc/fstab file from the DDI partition types
///
/// `root` is the root of the system the file is written for, which is `/` itself when this runs
/// inside the chroot of the installation.
///
/// The mount whose mountpoint is `/` is left out when `root` is an ostree deployment
/// ([`is_ostree_deployment`]): the bootloader writes the root device and its flags into the kernel
/// command line (`root=UUID=… rootflags=…`), the initramfs mounts the root from there, and the
/// deployment is then reached through a composefs image that is not reconfigured after it is
/// mounted. A `/` entry would make `systemd-remount-fs.service` remount that root with the entry's
/// options, which fails with `mount: /: fsconfig() failed: overlay: No changes allowed in
/// reconfigure` and leaves the boot degraded on every start. `bootc install` writes no `/` entry
/// for the same reason. A traditional deployment is mounted from fstab instead, so it keeps one.
///
/// The filesystem type of an entry is the one the disk provisioner read from the `Format=` of the
/// partition's repart definition ([`Mount::fstype`]); for an encrypted partition that is the type
/// of the filesystem inside the LUKS container. A mount that carries none is a broken invariant:
/// `Playbook::setup_system` fills in every missing type on the host, where the devices are
/// visible and the tools to probe them exist, before it enters the chroot this module runs in.
///
/// The type is never probed here, because this runs inside the chroot of the installed system:
/// the root of that chroot is a directory inside a btrfs volume, so the mount of the volume sits
/// above the chroot root and `/proc/mounts` there lists neither it nor its device, only the
/// partitions that are bind mounted into the deployment such as `/boot` and the ESP. `lsblk` and
/// `blkid` would have to be installed in the image to probe the superblock instead, which nothing
/// guarantees, and the LUKS container of an encrypted partition would show as `crypto_LUKS`
/// rather than as the filesystem inside it.
///
/// # Errors
///
/// Returns an error if a mount carries no filesystem type, or if an entry cannot be generated.
pub fn generate_fstab(mounts: &Mounts, root: &Path) -> color_eyre::Result<String> {
    let mut fstab = String::new();

    let ostree = is_ostree_deployment(root);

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
        if ostree && mount.mountpoint == Path::new("/") {
            tracing::info!(
                mountpoint = %mount.mountpoint.display(),
                "Leaving the root mount out of fstab: the deployment mounts it from the kernel \
                 command line"
            );
            continue;
        }
        tracing::trace!(?mount.partition, "Processing partition");

        let fstype = mount.fstype.as_deref().ok_or_else(|| {
            eyre!(
                "cannot determine the filesystem type of {}",
                mount.partition.display()
            )
        })?;
        let entry = fstab_entry(mount, fstype)?;
        writeln!(&mut fstab, "{entry}").unwrap();
    }

    Ok(fstab)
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
#[tracing::instrument(
    skip_all,
    fields(mountpoint = %mount.mountpoint.display(), fstype = %fstype)
)]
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

    #[test]
    fn generate_fstab_rejects_a_mount_without_a_filesystem_type() {
        // The type is filled in on the host before the chroot is entered, so a mount that reaches
        // this module without one means that step was skipped, not that the type is unknown.
        let root = tempfile::tempdir().unwrap();
        let mounts = Mounts(vec![mount("/dev/nonexistent-vda4", "/", None)]);

        let err = generate_fstab(&mounts, root.path()).unwrap_err();
        let err = format!("{err:#}");
        assert!(
            err.contains("cannot determine the filesystem type of"),
            "unexpected error: {err}"
        );
        assert!(
            err.contains("/dev/nonexistent-vda4"),
            "the error does not name the device: {err}"
        );
    }

    #[test]
    fn generate_fstab_uses_the_declared_filesystem_type() {
        // `/dev/null` is a device lsblk accepts but has no UUID, so writing the entry fails on the
        // UUID: the declared type was used without anything being probed for it.
        let root_dir = tempfile::tempdir().unwrap();
        let mut root = mount("/dev/null", "/", None);
        root.fstype = Some("btrfs".to_owned());
        let mounts = Mounts(vec![root]);

        let err = generate_fstab(&mounts, root_dir.path()).unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("can't find uuid"), "unexpected error: {err}");
    }

    #[test]
    fn an_ostree_deployment_leaves_the_root_mount_out_of_fstab() {
        // The only mount names a device that has no UUID, so an entry for it cannot be written: the
        // call succeeds because the root entry is skipped, and fails on a deployment that takes
        // its root from fstab.
        let mut root = mount("/dev/null", "/", None);
        root.fstype = Some("btrfs".to_owned());
        let mounts = Mounts(vec![root]);

        let deployment = tempfile::tempdir().unwrap();
        std::fs::write(deployment.path().join(".ostree.cfs"), b"").unwrap();
        let fstab = generate_fstab(&mounts, deployment.path()).unwrap();
        assert!(fstab.is_empty(), "unexpected fstab: {fstab}");

        let traditional = tempfile::tempdir().unwrap();
        let err = generate_fstab(&mounts, traditional.path()).unwrap_err();
        assert!(
            format!("{err:#}").contains("can't find uuid"),
            "the root entry was not written for a traditional deployment: {err:#}"
        );
    }

    #[test]
    fn a_root_with_the_ostree_tools_is_a_deployment() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!is_ostree_deployment(dir.path()));
        std::fs::create_dir_all(dir.path().join("usr/lib/ostree")).unwrap();
        assert!(is_ostree_deployment(dir.path()));
    }

    #[test]
    fn the_composefs_marker_makes_a_deployment() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".ostree.cfs"), b"").unwrap();
        assert!(is_ostree_deployment(dir.path()));
    }

    #[test]
    fn a_linked_ostree_directory_makes_a_deployment() {
        // `usr/lib/ostree` is a symlink into the sysroot in some layouts, and the marker is checked
        // as a path of its own: `exists` would follow the link and miss a target that is not
        // reachable from here.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("usr/lib")).unwrap();
        std::os::unix::fs::symlink("../../sysroot/ostree", dir.path().join("usr/lib/ostree"))
            .unwrap();
        assert!(is_ostree_deployment(dir.path()));
    }

    #[test]
    fn an_encrypted_partition_without_a_mapper_device_is_an_error() {
        // `MAPPER_CACHE` holds no entry for this partition because nothing in this test opens it,
        // so its decrypted device is unknown and its entry cannot be written.
        let _cache = crate::backend::mounts::lock_mapper_cache();
        let dir = tempfile::tempdir().unwrap();
        let mut root = mount(
            "/dev/nonexistent-encrypted-partition",
            "/",
            Some(EncryptionOption::KeyFile),
        );
        root.fstype = Some("btrfs".to_owned());
        let mounts = Mounts(vec![root]);

        let err = generate_fstab(&mounts, dir.path()).unwrap_err();
        let err = format!("{err:#}");
        assert!(err.contains("decrypted"), "unexpected error: {err}");
    }

    #[test]
    fn an_encrypted_partition_must_have_been_decrypted_before_its_entry_is_written() {
        // A mount that claims to be encrypted, but whose partition was never opened, so there is
        // no mapper device to take the UUID from. `MAPPER_CACHE` is empty of this partition because
        // nothing in this test opens it.
        let _cache = crate::backend::mounts::lock_mapper_cache();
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
