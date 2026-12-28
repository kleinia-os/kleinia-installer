use super::{DiskProblem, MountedAt, Partition, Process};
use crate::prelude::*;
use libreadymade::disks::Disk;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

const EFI_PARTITION_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

const PARTITION_TOOLS: &[&str] = &[
    "gparted.desktop",
    "org.gnome.DiskUtility.desktop",
    "org.kde.partitionmanager.desktop",
    "blivet-gui.desktop",
];

#[must_use]
pub fn is_uefi() -> bool {
    libreadymade::backend::util::sys::check_uefi()
}

#[must_use]
pub fn has_tpm2() -> bool {
    std::fs::read_to_string("/sys/class/tpm/tpm0/tpm_version_major")
        .ok()
        .and_then(|version| version.trim().parse::<u32>().ok())
        .is_some_and(|version| version >= 2)
}

/// List the disks that can be installed to. Runs os-prober, so it can take several seconds.
pub fn scan_disks() -> Result<Vec<Disk>> {
    // `detect_os` panics when the block devices cannot be read
    std::panic::catch_unwind(libreadymade::disks::detect_os)
        .map_err(|_| eyre!("cannot list the block devices"))
}

#[must_use]
pub fn disk_problem(disk: &Path) -> Option<DiskProblem> {
    let mounts = match mounts_of(disk) {
        Ok(mounts) => mounts,
        Err(err) => return Some(DiskProblem::CheckFailed(format!("{err:#}"))),
    };
    if !mounts.is_empty() {
        return Some(DiskProblem::Mounted(mounts));
    }
    match processes_using(disk) {
        Ok(processes) if processes.is_empty() => None,
        Ok(processes) => Some(DiskProblem::OpenBy(processes)),
        Err(err) => Some(DiskProblem::CheckFailed(format!("{err:#}"))),
    }
}

/// Unmount every filesystem of `disk`, and nothing else.
///
/// This goes through UDisks, which asks for authorisation when the mount belongs to another user
/// and refuses while files on it are open.
pub fn unmount(disk: &Path) -> Result<()> {
    // a device mounted in several places needs one call for each of them
    for mount in mounts_of(disk)? {
        let output = Command::new("udisksctl")
            .args(["unmount", "--block-device", &mount.device])
            .output()
            .wrap_err("cannot run udisksctl")?;
        if !output.status.success() {
            bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
        }
    }
    Ok(())
}

pub fn has_efi_partition(disk: &Path) -> Result<bool> {
    let output = Command::new("lsblk")
        .args(["--noheadings", "--output", "PARTTYPE"])
        .arg(disk)
        .output()
        .wrap_err("cannot run lsblk")?;
    if !output.status.success() {
        bail!(
            "lsblk failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.trim() == EFI_PARTITION_TYPE))
}

pub fn list_partitions() -> Result<Vec<Partition>> {
    let mut partitions = lsblk::BlockDevice::list()?
        .into_iter()
        .filter(lsblk::BlockDevice::is_part)
        .map(|part| Partition {
            path: part.fullname.display().to_string(),
            // sysfs counts in sectors of 512 bytes
            size: part.capacity().ok().flatten().unwrap_or_default() * 512,
        })
        .collect_vec();
    partitions.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(partitions)
}

pub fn partition_tools() -> Vec<gtk::gio::DesktopAppInfo> {
    PARTITION_TOOLS
        .iter()
        .filter_map(|id| gtk::gio::DesktopAppInfo::new(id))
        .collect()
}

pub fn restart() -> Result<()> {
    let output = Command::new("systemctl")
        .arg("reboot")
        .output()
        .wrap_err("cannot run systemctl")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

fn mounts_of(disk: &Path) -> Result<Vec<MountedAt>> {
    Ok(lsblk::Mount::list()
        .wrap_err("cannot list the mounted filesystems")?
        .filter(|mount| is_on_disk(Path::new(&mount.device), disk))
        .map(|mount| MountedAt {
            device: mount.device,
            mountpoint: unescape_mountpoint(&mount.mountpoint.to_string_lossy()),
        })
        .collect())
}

/// Whether `device` is `disk` itself or one of its partitions.
///
/// The kernel names partitions `sda1`, and `nvme0n1p1` when the disk name ends in a digit.
fn is_on_disk(device: &Path, disk: &Path) -> bool {
    let (device, disk) = (device.to_string_lossy(), disk.to_string_lossy());
    let Some(suffix) = device.strip_prefix(&*disk) else {
        return false;
    };
    let number = if disk.ends_with(|c: char| c.is_ascii_digit()) {
        suffix.strip_prefix('p')
    } else {
        Some(suffix)
    };
    suffix.is_empty()
        || number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Decode the octal escapes used in `/proc/mounts` for spaces, tabs, newlines and backslashes.
fn unescape_mountpoint(escaped: &str) -> PathBuf {
    PathBuf::from(
        escaped
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\"),
    )
}

/// Find the processes that hold `disk` or one of its partitions open.
///
/// Only processes whose file descriptors the current user may inspect can be found.
fn processes_using(disk: &Path) -> std::io::Result<Vec<Process>> {
    Ok(std::fs::read_dir("/proc")?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_string_lossy().parse::<u32>().ok())
        .filter(|pid| holds_open(*pid, disk))
        .map(|pid| Process {
            pid,
            name: std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .map_or_else(|_| pid.to_string(), |name| name.trim().to_owned()),
        })
        .collect())
}

fn holds_open(pid: u32, disk: &Path) -> bool {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|fd| std::fs::read_link(fd.path()).ok())
        .any(|target| is_on_disk(&target, disk))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_belong_to_their_own_disk_only() {
        let on = |device: &str, disk: &str| is_on_disk(Path::new(device), Path::new(disk));
        assert!(on("/dev/sda", "/dev/sda"));
        assert!(on("/dev/sda12", "/dev/sda"));
        assert!(on("/dev/nvme0n1p3", "/dev/nvme0n1"));
        assert!(!on("/dev/sdaa1", "/dev/sda"));
        assert!(!on("/dev/nvme0n10", "/dev/nvme0n1"));
        assert!(!on("/dev/nvme0n10p1", "/dev/nvme0n1"));
        assert!(!on("/dev/sdb1", "/dev/sda"));
        assert!(!on("tmpfs", "/dev/sda"));
    }

    #[test]
    fn mountpoints_are_unescaped() {
        assert_eq!(
            unescape_mountpoint(r"/run/media/liveuser/My\040Disk"),
            PathBuf::from("/run/media/liveuser/My Disk")
        );
        assert_eq!(unescape_mountpoint(r"/a\134040"), PathBuf::from(r"/a\040"));
    }

    #[test]
    fn an_unknown_disk_has_no_problem() {
        assert_eq!(disk_problem(Path::new("/dev/does-not-exist")), None);
    }

    #[test]
    fn a_missing_disk_is_an_error_when_looking_for_an_efi_partition() {
        assert!(has_efi_partition(Path::new("/dev/does-not-exist")).is_err());
    }
}
