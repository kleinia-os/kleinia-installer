//! Canned answers for designing and testing the interface. Nothing here touches the system.
//!
//! `READYMADE_DEMO` selects a scenario: `ok` (the default), `scan`, `scan-failed`, `no-disk`,
//! `busy`, `open`, `unmount-failed`, `efi`, `fail`, `refused` or `bios`. `READYMADE_DEMO_STEP_MS` sets how
//! long each installation phase takes.

use super::{
    DiskProblem, FailurePoint, InstallEvent, InstallFailure, InstallRequest, MountedAt, Partition,
    Process,
};
use crate::prelude::*;
use libreadymade::{
    disks::Disk,
    playbook::{Phase, PlaybookProgress},
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::Duration,
};

static UNMOUNTED: AtomicBool = AtomicBool::new(false);

fn scenario() -> String {
    std::env::var("READYMADE_DEMO").unwrap_or_else(|_| "ok".to_owned())
}

fn step() -> Duration {
    let ms = std::env::var("READYMADE_DEMO_STEP_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .unwrap_or(3200);
    Duration::from_millis(ms)
}

#[must_use]
pub fn is_uefi() -> bool {
    scenario() != "bios"
}

#[must_use]
pub const fn has_tpm2() -> bool {
    true
}

pub fn scan_disks() -> Result<Vec<Disk>> {
    match scenario().as_str() {
        "scan" => sleep(Duration::from_secs(600)),
        "scan-failed" => {
            sleep(Duration::from_millis(400));
            return Err(eyre!("cannot list the block devices"));
        }
        "no-disk" => {
            sleep(Duration::from_millis(400));
            return Ok(vec![]);
        }
        _ => {}
    }
    Ok(vec![
        Disk {
            disk_name: "Samsung SSD 990 PRO (demo0n1)".to_owned(),
            os_name: Some("Windows 11".to_owned()),
            devpath: "/dev/demo0n1".into(),
            size: bytesize::ByteSize::b(1_000_204_886_016),
        },
        Disk {
            disk_name: "WD Blue (demob)".to_owned(),
            os_name: None,
            devpath: "/dev/demob".into(),
            size: bytesize::ByteSize::b(500_107_862_016),
        },
    ])
}

#[must_use]
pub fn disk_problem(disk: &Path) -> Option<DiskProblem> {
    if disk != Path::new("/dev/demob") || UNMOUNTED.load(Ordering::Relaxed) {
        return None;
    }
    match scenario().as_str() {
        "busy" | "unmount-failed" => Some(DiskProblem::Mounted(vec![MountedAt {
            device: "/dev/demob1".to_owned(),
            mountpoint: "/run/media/liveuser/data".into(),
        }])),
        "open" => Some(DiskProblem::OpenBy(vec![Process {
            pid: 4242,
            name: "gparted".to_owned(),
        }])),
        _ => None,
    }
}

pub fn unmount(_disk: &Path) -> Result<()> {
    sleep(Duration::from_millis(400));
    if scenario() == "unmount-failed" {
        return Err(eyre!("target is busy"));
    }
    UNMOUNTED.store(true, Ordering::Relaxed);
    Ok(())
}

pub fn has_efi_partition(_disk: &Path) -> Result<bool> {
    Ok(scenario() == "efi")
}

pub fn list_partitions() -> Result<Vec<Partition>> {
    Ok([
        ("/dev/demo0n1p1", 629_145_600),
        ("/dev/demo0n1p2", 2_147_483_648),
        ("/dev/demo0n1p3", 997_000_000_000),
    ]
    .map(|(path, size)| Partition {
        path: path.to_owned(),
        size,
    })
    .to_vec())
}

#[must_use]
pub const fn partition_tools() -> Vec<gtk::gio::DesktopAppInfo> {
    vec![]
}

pub fn restart() -> Result<()> {
    Err(eyre!("this is a demo"))
}

pub fn install(
    _request: &InstallRequest,
    on_event: impl Fn(InstallEvent) + Send + 'static,
) -> Result<(), InstallFailure> {
    let phases = vec![Phase::Disk, Phase::Files, Phase::System, Phase::Cleanup];
    if scenario() == "refused" {
        return Err(InstallFailure {
            point: FailurePoint::NotStarted,
            report: "Error executing command as another user: Not authorized".to_owned(),
        });
    }
    on_event(InstallEvent::Plan(phases.clone()));
    for phase in phases {
        on_event(InstallEvent::Progress(PlaybookProgress::Phase(phase)));
        if phase == Phase::System {
            on_event(InstallEvent::Progress(PlaybookProgress::PostModule(
                "Fstab".to_owned(),
                0,
                1,
            )));
            if scenario() == "fail" {
                return Err(InstallFailure {
                    point: FailurePoint::During(phase),
                    report: "bootc install to-filesystem: Installing bootloader: exit status 1"
                        .to_owned(),
                });
            }
        }
        sleep(step());
    }
    Ok(())
}
