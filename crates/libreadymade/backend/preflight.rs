//! The checks an installation passes before it touches the destination disk.
//!
//! An installation that gives up after the disk has been partitioned has already destroyed what
//! was on it, and the failure is usually only reported once the system has been copied, which
//! takes minutes. Everything that can be told before the first byte is written is told here: the
//! host programs the playbook calls, the image it copies, the programs the post-installation
//! modules need inside that image, the partition definitions, the prerequisites of encryption,
//! the destination disk itself and the space the installation needs.
//!
//! [`run`] runs every check even after one of them failed, so that a failure names all of them at
//! once instead of one after the other.

use crate::backend::postinstall::PostInstallModule;
use crate::backend::provisioners::disk::repart::{SystemdRepartData, is_encryptable};
use crate::backend::provisioners::filesystem::{OCI_COPY_SOURCE_PREFIXES, is_oci_copy_source};
use crate::backend::provisioners::{DiskProvisioner, FileSystemProvisioner};
use crate::backend::util::sys::check_uefi;
use crate::playbook::Playbook;
use crate::prelude::*;
use repart::{EncryptOption, PartTypeIdent, Partition};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};

/// The space the installation needs beyond the image and the partitions themselves, for the
/// metadata of the filesystems, the temporary files of the post-installation modules and the
/// difference between the image and what unpacking it takes.
const HEADROOM: u64 = 2 * 1024 * 1024 * 1024;

/// The free space the installation needs in `/tmp` and `/run`.
///
/// Both are a `tmpfs` of the live session, which is backed by memory: the installer keeps its log
/// and the LUKS key file there, and a live session whose scratch space is full fails halfway
/// through with a write error that names none of the causes.
const FREE_SCRATCH: u64 = 256 * 1024 * 1024;

/// The memory the installation needs, since the live session keeps its whole system in memory.
const MEMORY: u64 = 1024 * 1024 * 1024;

/// The GPT type UUID the repart definitions use to name the BIOS-BOOT partition.
const BIOS_BOOT_TYPE: &str = "21686148-6449-6E6F-744E-656564454649";

/// Where a system keeps the programs its modules call.
const PROGRAM_DIRECTORIES: [&str; 4] = ["usr/bin", "usr/sbin", "bin", "sbin"];

/// The file that names the major version of the first TPM of the machine.
const TPM_VERSION: &str = "/sys/class/tpm/tpm0/tpm_version_major";

/// A requirement of the installation that is checked before the destination disk is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// The name of the check, which the interface uses to look up a localized title for it. It is
    /// part of the interface and stays stable.
    pub id: &'static str,
    /// Whether the requirement holds.
    pub passed: bool,
    /// What the check found, in the words of the check.
    ///
    /// Set when the check failed, and when it could not be carried out and therefore proves
    /// nothing either way, so that the reason is in the report instead of being guessed at.
    pub detail: Option<String>,
}

impl Check {
    #[must_use]
    const fn passed(id: &'static str, detail: Option<String>) -> Self {
        Self {
            id,
            passed: true,
            detail,
        }
    }

    #[must_use]
    fn failed(id: &'static str, detail: impl Into<String>) -> Self {
        Self {
            id,
            passed: false,
            detail: Some(detail.into()),
        }
    }
}

/// Check the requirements of `playbook` against the machine the installer runs on.
///
/// Every check runs, even when an earlier one failed, so that the caller can report all of them at
/// once.
#[must_use]
pub fn run(playbook: &Playbook) -> Vec<Check> {
    let (image, image_size) = image_check(playbook);
    vec![
        tools_check(playbook),
        image,
        image_layout_check(playbook),
        definitions_check(playbook),
        encryption_check(playbook),
        disk_check(&playbook.destination_disk),
        space_check(playbook, image_size),
        environment_check(),
    ]
}

/// The report of the failed checks of `checks`, or `None` when they all passed.
///
/// The report names every failed check with what it found and closes with the fact that the
/// installation has not touched the disk, which is what the user needs to know before trying
/// again.
#[must_use]
pub fn failure_report(checks: &[Check]) -> Option<String> {
    let failed = checks
        .iter()
        .filter(|check| !check.passed)
        .map(|check| {
            format!(
                "  {}: {}",
                check.id,
                check.detail.as_deref().unwrap_or("failed")
            )
        })
        .collect_vec();
    if failed.is_empty() {
        return None;
    }
    Some(format!(
        "The installation cannot start:\n{}\nNothing has been written to the disk.",
        failed.join("\n")
    ))
}

/// What the installation copies the system from.
enum Source {
    /// A directory that is copied as it is, such as the root of the live system.
    Directory(PathBuf),
    /// An image file that is mounted before it is copied.
    ImageFile(PathBuf),
    /// An OCI image reference with the transport prefix that tells podman where to look for it.
    Image(String),
}

/// What `playbook` copies the system from, if it copies one at all.
///
/// # Errors
///
/// Returns an error if the playbook names a copy source that cannot be used at all, an empty
/// string.
fn source(playbook: &Playbook) -> Result<Option<Source>, String> {
    match (&playbook.disk_provisioner, &playbook.filesystem_provisioner) {
        (_, Some(FileSystemProvisioner::Bootc(bootc))) => {
            Ok(Some(Source::Image(bootc.imgref.trim().to_owned())))
        }
        (_, Some(FileSystemProvisioner::Copy(copy))) => match copy.copy_source.trim() {
            "" => Err("the playbook has an empty copy source".to_owned()),
            copy_source => Ok(Some(path_or_image(copy_source))),
        },
        (DiskProvisioner::Repart(repart), None) => {
            Ok((repart.copy_source.as_ref()).map(|path| path_or_image(&path.to_string_lossy())))
        }
        (DiskProvisioner::Manual(_), None) => Ok(None),
    }
}

/// Whether `copy_source`, which is a path or an OCI image reference, names an OCI image.
fn path_or_image(copy_source: &str) -> Source {
    if is_oci_copy_source(copy_source) {
        Source::Image(copy_source.to_owned())
    } else {
        let path = PathBuf::from(copy_source);
        if path.is_file() {
            Source::ImageFile(path)
        } else {
            Source::Directory(path)
        }
    }
}

/// The part of `reference` that follows its transport prefix, which is the name
/// `podman image inspect` takes.
fn without_transport(reference: &str) -> &str {
    OCI_COPY_SOURCE_PREFIXES
        .iter()
        .find_map(|prefix| reference.strip_prefix(prefix))
        .unwrap_or(reference)
}

/// The size in bytes `podman image inspect` reports for `reference`, if it reports one.
///
/// # Errors
///
/// Returns the reason podman gave when the image cannot be inspected, which is how a missing image
/// is told apart from a broken one.
fn image_size(reference: &str) -> Result<Option<u64>, String> {
    let output = Command::new("podman")
        .args(["image", "inspect", "--format", "{{.Size}}"])
        .arg(reference)
        .output()
        .map_err(|e| format!("`podman image inspect {reference}` cannot be run: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!(
                "`podman image inspect {reference}` failed with {}",
                output.status
            )
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().parse().ok())
}

/// Whether the image the installation copies is one the machine already holds, rather than one
/// that has to be pulled while the disk is being written.
fn is_local_image(reference: &str) -> bool {
    reference.starts_with("containers-storage:")
}

/// Check that a copy source that is a path is there, and that a directory source holds a tree that
/// can be copied.
fn path_source_check(id: &'static str, path: &Path, directory: bool) -> Check {
    if !path.exists() {
        return Check::failed(
            id,
            format!("the copy source {} does not exist", path.display()),
        );
    }
    if directory && !path.is_dir() {
        return Check::failed(
            id,
            format!(
                "the copy source {} is not a directory, so there is no system tree to copy from it",
                path.display()
            ),
        );
    }
    Check::passed(
        id,
        Some(format!("the system is copied from {}", path.display())),
    )
}

/// Check that the image `reference` is where the installation expects it, and report its size for
/// the space check.
///
/// An image the machine does not hold is only reported, not refused, unless the transport says it
/// has to be there: the installation pulls an image it is given as a remote reference anyway.
fn image_reference_check(id: &'static str, reference: &str) -> (Check, Option<u64>) {
    let name = without_transport(reference);
    match image_size(name) {
        Ok(size) => (
            Check::passed(
                id,
                Some(format!(
                    "{name} is in the local container storage ({})",
                    size.map_or_else(
                        || "the size is not reported".to_owned(),
                        |size| bytesize::ByteSize::b(size).to_string()
                    )
                )),
            ),
            size,
        ),
        Err(detail) if is_local_image(reference) => (
            Check::failed(
                id,
                format!("{name} is not in the local container storage: {detail}"),
            ),
            None,
        ),
        Err(_) => (
            Check::passed(
                id,
                Some(format!(
                    "{name} is not in the local container storage and is pulled while the installation copies it"
                )),
            ),
            None,
        ),
    }
}

/// Check that the image the installation copies is where the installation expects it, and report
/// its size for the space check.
fn image_check(playbook: &Playbook) -> (Check, Option<u64>) {
    const ID: &str = "image";
    match source(playbook) {
        Ok(Some(Source::Directory(path))) => (path_source_check(ID, &path, true), None),
        Ok(Some(Source::ImageFile(path))) => {
            let size = std::fs::metadata(&path).ok().map(|metadata| metadata.len());
            (path_source_check(ID, &path, false), size)
        }
        Ok(Some(Source::Image(reference))) => image_reference_check(ID, &reference),
        Ok(None) => (
            Check::passed(
                ID,
                Some("the playbook copies no system onto the disk".to_owned()),
            ),
            None,
        ),
        Err(detail) => (Check::failed(ID, detail), None),
    }
}

/// The mounts the post-installation modules work with, put on the image by podman for as long as
/// the guard lives.
///
/// podman creates and mounts a working container for an image, so the mount has to be taken off
/// again on every way out of the image check, including the failing ones: a mount left behind
/// keeps the image busy for the next run.
struct PodmanMount {
    reference: String,
}

impl PodmanMount {
    /// Mount the image `reference` read-only on a path under the storage of podman.
    ///
    /// # Errors
    ///
    /// Returns the reason podman gave when the image cannot be mounted.
    fn new(reference: &str) -> Result<(Self, PathBuf), String> {
        let output = Command::new("podman")
            .args(["mount", reference])
            .output()
            .map_err(|e| format!("`podman mount {reference}` cannot be run: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if stderr.is_empty() {
                format!("`podman mount {reference}` failed with {}", output.status)
            } else {
                stderr
            });
        }
        let root = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if root.is_empty() {
            return Err(format!("`podman mount {reference}` named no mount point"));
        }
        Ok((
            Self {
                reference: reference.to_owned(),
            },
            PathBuf::from(root),
        ))
    }
}

impl Drop for PodmanMount {
    fn drop(&mut self) {
        match Command::new("podman")
            .args(["unmount", &self.reference])
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(status) => {
                tracing::warn!("`podman unmount {}` failed with {status}", self.reference);
            }
            Err(e) => {
                tracing::warn!("`podman unmount {}` cannot be run: {e}", self.reference);
            }
        }
    }
}

/// The programs the post-installation modules call inside the installed system, each with the
/// module that calls it.
fn required_target_programs(playbook: &Playbook) -> Vec<(&'static str, &'static str)> {
    (playbook.postinstall.iter())
        .flat_map(|module| {
            (module.requires_in_target().iter()).map(move |program| (*program, module.name()))
        })
        .collect()
}

/// The programs of `required` that the system at `root` does not hold.
fn missing_target_programs(root: &Path, required: &[(&'static str, &'static str)]) -> Vec<String> {
    (required.iter())
        .filter(|(program, _)| {
            !PROGRAM_DIRECTORIES
                .iter()
                .any(|directory| root.join(directory).join(program).is_file())
        })
        .map(|(program, module)| format!("{program} (for the {module} module)"))
        .collect()
}

/// Check that the image holds what the post-installation modules need before the disk is touched.
///
/// The image is mounted read-only and taken off again before this returns, whether the checks
/// pass or not.
fn image_layout_check(playbook: &Playbook) -> Check {
    const ID: &str = "image-layout";
    let source = match source(playbook) {
        Ok(Some(source)) => source,
        Ok(None) => {
            return Check::passed(
                ID,
                Some("the playbook copies no system onto the disk".to_owned()),
            );
        }
        Err(detail) => return Check::failed(ID, detail),
    };

    let (root, _mounted) = match source {
        Source::Directory(path) => {
            if !path.is_dir() {
                return Check::failed(
                    ID,
                    format!(
                        "the copy source {} is not a directory, so the system it holds cannot be inspected",
                        path.display()
                    ),
                );
            }
            (path, None)
        }
        Source::ImageFile(path) => {
            return Check::passed(
                ID,
                Some(format!(
                    "{} is an image file whose layout can only be inspected once it is mounted",
                    path.display()
                )),
            );
        }
        Source::Image(reference) => match PodmanMount::new(&reference) {
            Ok((mount, root)) => (root, Some(mount)),
            Err(detail) => {
                return Check::failed(
                    ID,
                    format!("the image {reference} cannot be looked into: {detail}"),
                );
            }
        },
    };

    if !root.join("etc").is_dir() {
        return Check::failed(
            ID,
            "the image has no /etc directory, so the post-installation modules have nowhere to write the configuration of the installed system"
                .to_owned(),
        );
    }

    let required = required_target_programs(playbook);
    let missing = missing_target_programs(&root, &required);
    if missing.is_empty() {
        Check::passed(
            ID,
            Some(if required.is_empty() {
                "the image has an /etc directory and the modules call no program inside it"
                    .to_owned()
            } else {
                format!(
                    "the image holds the programs the post-installation modules call: {}",
                    required
                        .iter()
                        .map(|(program, _)| *program)
                        .collect_vec()
                        .join(", ")
                )
            }),
        )
    } else {
        Check::failed(
            ID,
            format!(
                "the image does not hold {}, which the post-installation modules call inside the installed system",
                missing.join(", ")
            ),
        )
    }
}

/// The host programs `playbook` calls, in the order the installation meets them.
fn required_tools(playbook: &Playbook) -> Vec<&'static str> {
    let mut tools = vec!["umount"];
    match &playbook.disk_provisioner {
        DiskProvisioner::Repart(_) => tools.push("systemd-repart"),
        DiskProvisioner::Manual(_) => {}
    }
    match &playbook.filesystem_provisioner {
        Some(FileSystemProvisioner::Bootc(bootc)) => {
            tools.push("bootc");
            if is_local_image(bootc.imgref.trim()) {
                // `bootc` reads the system it copies from the container storage itself, but the
                // installation pulls the image into that storage with podman.
                tools.push("podman");
            }
        }
        Some(FileSystemProvisioner::Copy(copy)) if is_oci_copy_source(copy.copy_source.trim()) => {
            tools.push("podman");
        }
        Some(FileSystemProvisioner::Copy(_)) | None => {}
    }
    if playbook.encryption.is_some() {
        tools.push("cryptsetup");
    }
    tools.sort_unstable();
    tools.dedup();
    tools
}

/// Whether `name` is an executable file in the `PATH` of the installer.
fn command_in_path(name: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|directory| {
        std::fs::metadata(directory.join(name))
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    })
}

/// The entries of `required` that are missing from the installer, as `exists` tells it.
fn missing_tools(required: &[&'static str], exists: impl Fn(&str) -> bool) -> Vec<&'static str> {
    (required.iter())
        .filter(|tool| !exists(tool))
        .copied()
        .collect()
}

/// Check that the installer has the programs the playbook calls on the live system.
fn tools_check(playbook: &Playbook) -> Check {
    const ID: &str = "tools";
    let required = required_tools(playbook);
    let missing = missing_tools(&required, command_in_path);
    if missing.is_empty() {
        Check::passed(
            ID,
            Some(format!(
                "the installer has the programs the installation calls: {}",
                required.join(", ")
            )),
        )
    } else {
        Check::failed(
            ID,
            format!(
                "the installer is missing {}, which the installation calls on the live system",
                missing.join(", ")
            ),
        )
    }
}

/// Whether `partition` is the BIOS-BOOT partition, which a repart definition names by its GPT type
/// UUID rather than by an identifier such as `esp` or `root`.
fn is_bios_boot(partition: &Partition) -> bool {
    matches!(
        &partition.part_type,
        PartTypeIdent::Unknown(identifier) if identifier.eq_ignore_ascii_case(BIOS_BOOT_TYPE)
    )
}

/// How a failed check names `partition` in its report.
fn describe(partition: &Partition) -> String {
    match (&partition.label, partition.mount_point.first()) {
        (Some(label), _) => label.clone(),
        (None, Some(mount_point)) => mount_point.clone(),
        (None, None) => format!("{:?}", partition.part_type),
    }
}

/// Check that the repart definitions describe a system that this machine can boot.
fn definitions_check(playbook: &Playbook) -> Check {
    let DiskProvisioner::Repart(repart) = &playbook.disk_provisioner else {
        return Check::passed(
            "definitions",
            Some("the playbook does not partition the disk itself".to_owned()),
        );
    };
    check_definitions(
        &repart.directory,
        check_uefi(),
        playbook.encryption.is_some(),
    )
}

/// Check the repart definitions in `directory` against what a system of `uefi` that encrypts its
/// data when `encrypted` needs.
fn check_definitions(directory: &Path, uefi: bool, encrypted: bool) -> Check {
    const ID: &str = "definitions";
    let configs = match SystemdRepartData::get_configs(directory) {
        Ok(configs) => configs,
        Err(e) => {
            return Check::failed(
                ID,
                format!(
                    "the repart definitions in {} cannot be read: {e}",
                    directory.display()
                ),
            );
        }
    };
    let partitions = (configs.configs.values())
        .map(|config| &config.partition)
        .collect_vec();
    let mut problems = Vec::new();

    if partitions.is_empty() {
        problems.push(format!(
            "{} holds no repart definition, so the disk would not be partitioned at all",
            directory.display()
        ));
    }
    match (partitions.iter())
        .filter(|partition| matches!(partition.part_type, PartTypeIdent::Root))
        .count()
    {
        1 => {}
        0 => problems
            .push("no partition has Type=root, so there would be no system to boot".to_owned()),
        count => problems.push(format!(
            "{count} partitions have Type=root, but exactly one of them can hold the system"
        )),
    }
    let has_esp =
        (partitions.iter()).any(|partition| matches!(partition.part_type, PartTypeIdent::Esp));
    let has_bios_boot = (partitions.iter()).any(|partition| is_bios_boot(partition));
    match (uefi, has_esp, has_bios_boot) {
        (true, false, _) => problems.push(
            "this machine boots with UEFI but the definitions have no ESP partition (Type=esp) to boot from"
                .to_owned(),
        ),
        (false, _, false) => problems.push(format!(
            "this machine boots with a BIOS but the definitions have no BIOS-BOOT partition (Type={BIOS_BOOT_TYPE}) for the bootloader"
        )),
        _ => {}
    }

    for partition in &partitions {
        // With encryption enabled the provisioner adds `Encrypt=` to every partition that holds a
        // filesystem, so a label is needed even when the definition does not ask for encryption
        // itself: the kernel command line names the mapper after it.
        let is_encrypted = !matches!(partition.encrypt, EncryptOption::Off)
            || (encrypted && is_encryptable(partition));
        if is_encrypted && partition.label.is_none() {
            problems.push(format!(
                "the {} partition is encrypted but has no Label=, which the kernel command line needs to name its mapper",
                describe(partition)
            ));
        }
    }
    if encrypted && !(partitions.iter()).any(|partition| is_encryptable(partition)) {
        problems.push(
            "encryption is enabled but the definitions have no partition with a filesystem to encrypt, so the installed system would not be encrypted"
                .to_owned(),
        );
    }

    if problems.is_empty() {
        Check::passed(
            ID,
            Some(format!(
                "the {} repart definitions hold exactly one root partition and the partition this machine boots from",
                partitions.len()
            )),
        )
    } else {
        Check::failed(ID, problems.join("; "))
    }
}

/// Check that the machine can carry out the encryption the playbook asks for.
fn encryption_check(playbook: &Playbook) -> Check {
    const ID: &str = "encryption";
    let Some(encryption) = &playbook.encryption else {
        return Check::passed(
            ID,
            Some("the installation does not encrypt the system".to_owned()),
        );
    };

    let mut problems = Vec::new();
    if !command_in_path("cryptsetup") {
        problems.push(
            "cryptsetup is not installed on the installer, so the encrypted partitions of the target cannot be opened"
                .to_owned(),
        );
    }
    if encryption.tpm {
        match std::fs::read_to_string(TPM_VERSION) {
            Ok(version) if version.trim() == "2" => {}
            Ok(version) => problems.push(format!(
                "{TPM_VERSION} reports version {}, but the installation asks for a TPM 2.0",
                version.trim()
            )),
            Err(e) => problems.push(format!(
                "the installation asks for a TPM, but {TPM_VERSION} cannot be read: {e}"
            )),
        }
    }

    if problems.is_empty() {
        Check::passed(
            ID,
            Some(if encryption.tpm {
                "the installer can open encrypted partitions and the machine has a TPM 2.0"
                    .to_owned()
            } else {
                "the installer can open encrypted partitions".to_owned()
            }),
        )
    } else {
        Check::failed(ID, problems.join("; "))
    }
}

/// The directory in `/sys/class/block` that describes `device`, if the kernel knows it.
fn sysfs_entry(device: &Path) -> Option<PathBuf> {
    let node = std::fs::canonicalize(device).ok()?;
    let entry = Path::new("/sys/class/block").join(node.file_name()?);
    entry.exists().then_some(entry)
}

/// The device node of the whole disk `device` belongs to.
fn whole_disk_node(device: &Path) -> Option<PathBuf> {
    let entry = sysfs_entry(device)?;
    let entry = if entry.join("partition").exists() {
        std::fs::canonicalize(entry.join("..")).ok()?
    } else {
        entry
    };
    Some(Path::new("/dev").join(entry.file_name()?))
}

/// The capacity of `disk` in bytes, from sysfs, which reports it in 512-byte sectors.
fn disk_capacity(disk: &Path) -> Option<u64> {
    let sectors = std::fs::read_to_string(sysfs_entry(disk)?.join("size")).ok()?;
    sectors.trim().parse::<u64>().ok()?.checked_mul(512)
}

/// The device the live system the installer runs from sits on, if `path` names it.
///
/// The live media of the supported live sessions are named by a file that holds the device, by a
/// symlink to it, or by a mount point of it.
fn live_medium_device(path: &Path) -> Option<PathBuf> {
    if std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return std::fs::canonicalize(path).ok();
    }
    if path.is_dir() {
        let mount_table = std::fs::read_to_string("/proc/self/mounts").ok()?;
        return (mount_table.lines()).find_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let device = fields.next()?;
            let mountpoint = fields.next()?;
            (Path::new(mountpoint) == path).then(|| PathBuf::from(device))
        });
    }
    if path.is_file() {
        let device = std::fs::read_to_string(path).ok()?;
        let device = device.trim();
        return (!device.is_empty()).then(|| PathBuf::from(device));
    }
    None
}

/// The live medium `disk` is, if it is the medium the installer runs from.
fn live_medium_of(disk: &Path) -> Option<PathBuf> {
    let disk = whole_disk_node(disk)?;
    ["/run/initramfs/livedev", "/run/live/medium"]
        .iter()
        .filter_map(|path| live_medium_device(Path::new(path)))
        .find(|medium| whole_disk_node(medium).as_deref() == Some(disk.as_path()))
}

/// The mount points in `mount_table` that are backed by `disk` or one of its partitions.
fn mounted_mountpoints_of(disk: &Path, mount_table: &str) -> Vec<String> {
    (mount_table.lines())
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let device = fields.next()?;
            let mountpoint = fields.next()?;
            (device.starts_with("/dev/")
                && whole_disk_node(Path::new(device)).as_deref() == Some(disk))
            .then(|| mountpoint.to_owned())
        })
        .collect()
}

/// The mount points that are currently backed by `disk` or one of its partitions.
fn mountpoints_of(disk: &Path) -> Vec<String> {
    let Some(disk) = whole_disk_node(disk) else {
        return Vec::new();
    };
    match std::fs::read_to_string("/proc/self/mounts") {
        Ok(mount_table) => mounted_mountpoints_of(&disk, &mount_table),
        Err(e) => {
            // The disk check fails on a machine whose mount table cannot be read anyway, and it is
            // the one that has to name the reason.
            tracing::warn!("Failed to read the mount table: {e}");
            Vec::new()
        }
    }
}

/// Check that `disk` is a whole disk the installation may overwrite.
fn disk_check(disk: &Path) -> Check {
    const ID: &str = "disk";
    let Some(entry) = sysfs_entry(disk) else {
        return Check::failed(
            ID,
            format!(
                "{} does not exist or is not a block device the kernel knows",
                disk.display()
            ),
        );
    };
    if !std::fs::metadata(disk).is_ok_and(|metadata| metadata.file_type().is_block_device()) {
        return Check::failed(ID, format!("{} is not a block device", disk.display()));
    }
    match std::fs::read_to_string(entry.join("partition")) {
        Ok(number) => {
            return Check::failed(
                ID,
                format!(
                    "{} is partition {} of a disk, not a whole disk",
                    disk.display(),
                    number.trim()
                ),
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Check::failed(
                ID,
                format!(
                    "the kernel does not say whether {} is a partition: {e}",
                    disk.display()
                ),
            );
        }
    }
    if std::fs::read_to_string(entry.join("ro")).is_ok_and(|flag| flag.trim() == "1") {
        return Check::failed(ID, format!("{} is read-only", disk.display()));
    }
    if std::fs::read_to_string(entry.join("device/type")).is_ok_and(|kind| kind.trim() == "5") {
        return Check::failed(
            ID,
            format!("{} is a read-only optical drive", disk.display()),
        );
    }
    if let Some(medium) = live_medium_of(disk) {
        return Check::failed(
            ID,
            format!(
                "{} is the medium the installer runs from ({}), which cannot hold the installation as well",
                disk.display(),
                medium.display()
            ),
        );
    }
    let mountpoints = mountpoints_of(disk);
    if !mountpoints.is_empty() {
        return Check::failed(
            ID,
            format!(
                "{} is in use: {} is mounted from it",
                disk.display(),
                mountpoints.join(", ")
            ),
        );
    }

    Check::passed(
        ID,
        Some(disk_capacity(disk).map_or_else(
            || format!("{} is a whole disk", disk.display()),
            |capacity| {
                format!(
                    "{} is a whole disk of {}",
                    disk.display(),
                    bytesize::ByteSize::b(capacity)
                )
            },
        )),
    )
}

/// The partitions of the repart definitions of `playbook`, or none when it does not partition the
/// disk itself.
fn definitions_of(playbook: &Playbook) -> Vec<Partition> {
    let DiskProvisioner::Repart(repart) = &playbook.disk_provisioner else {
        return Vec::new();
    };
    match SystemdRepartData::get_configs(&repart.directory) {
        Ok(configs) => (configs.configs.into_values())
            .map(|config| config.partition)
            .collect(),
        Err(e) => {
            // The definitions check fails on definitions that cannot be read, and it is the one
            // that has to name the reason.
            tracing::debug!("The repart definitions cannot be read for the space check: {e}");
            Vec::new()
        }
    }
}

/// The space the partitions of `partitions` take at most.
///
/// A partition without a `SizeMaxBytes=` grows as far as the space allows, so its `SizeMinBytes=`
/// is what the installation can be sure of.
fn footprint_of(partitions: &[Partition]) -> u64 {
    (partitions.iter())
        .map(|partition| {
            partition
                .size_max_bytes
                .as_u64()
                .max(partition.size_min_bytes.as_u64())
        })
        .sum()
}

/// Check that the destination disk of `playbook` holds the system, its partitions and headroom,
/// given the size of the image it copies.
fn space_check(playbook: &Playbook, image: Option<u64>) -> Check {
    space_for(
        disk_capacity(&playbook.destination_disk),
        image,
        &definitions_of(playbook),
    )
}

/// Check `capacity` against what the installation needs for `image` and `partitions`.
fn space_for(capacity: Option<u64>, image: Option<u64>, partitions: &[Partition]) -> Check {
    const ID: &str = "space";
    let Some(image) = image else {
        return Check::passed(
            ID,
            Some(format!(
                "the size of the image is unknown, so the smallest disk it fits on cannot be told; it has to hold the image, {} and {} of headroom",
                bytesize::ByteSize::b(footprint_of(partitions)),
                bytesize::ByteSize::b(HEADROOM)
            )),
        );
    };
    let Some(capacity) = capacity else {
        return Check::failed(
            ID,
            "the capacity of the destination disk cannot be read, so it cannot be told whether the installation fits on it"
                .to_owned(),
        );
    };

    let partitions = footprint_of(partitions);
    let needed = (image).saturating_add(partitions).saturating_add(HEADROOM);
    if capacity < needed {
        Check::failed(
            ID,
            format!(
                "the destination disk holds {}, but the installation needs {}: {} for the image, {} for the partitions and {} of headroom",
                bytesize::ByteSize::b(capacity),
                bytesize::ByteSize::b(needed),
                bytesize::ByteSize::b(image),
                bytesize::ByteSize::b(partitions),
                bytesize::ByteSize::b(HEADROOM)
            ),
        )
    } else {
        Check::passed(
            ID,
            Some(format!(
                "the destination disk holds {} and the installation needs {}",
                bytesize::ByteSize::b(capacity),
                bytesize::ByteSize::b(needed)
            )),
        )
    }
}

/// The free space in `directory` in bytes.
fn free_space(directory: &str) -> Result<u64> {
    let stat = nix::sys::statvfs::statvfs(directory)
        .wrap_err_with(|| format!("Failed to read the free space of {directory}"))?;
    Ok(stat.blocks_available().saturating_mul(stat.fragment_size()))
}

/// The memory the machine has in bytes.
fn installed_memory() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let total = (meminfo.lines())
        .find(|line| line.starts_with("MemTotal:"))?
        .split_ascii_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()?;
    total.checked_mul(1024)
}

/// Check that the live session has the scratch space and the memory the installation needs.
fn environment_check() -> Check {
    const ID: &str = "environment";
    let mut problems = Vec::new();

    for directory in ["/tmp", "/run"] {
        match free_space(directory) {
            Ok(free) if free >= FREE_SCRATCH => {}
            Ok(free) => problems.push(format!(
                "{directory} holds {} free, the installation needs {} there to write its log and its key file",
                bytesize::ByteSize::b(free),
                bytesize::ByteSize::b(FREE_SCRATCH)
            )),
            Err(e) => problems.push(format!("{e:#}")),
        }
    }
    match installed_memory() {
        Some(memory) if memory >= MEMORY => {}
        Some(memory) => problems.push(format!(
            "the machine has {} of memory, the installation needs {}",
            bytesize::ByteSize::b(memory),
            bytesize::ByteSize::b(MEMORY)
        )),
        None => {
            problems.push("the memory of the machine cannot be read from /proc/meminfo".to_owned());
        }
    }

    if problems.is_empty() {
        Check::passed(
            ID,
            Some(format!(
                "the live session has {} of scratch space and {} of memory",
                bytesize::ByteSize::b(FREE_SCRATCH),
                bytesize::ByteSize::b(MEMORY)
            )),
        )
    } else {
        Check::failed(ID, problems.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::provisioners::disk::repart::Repart;
    use crate::backend::provisioners::filesystem::Bootc;
    use crate::playbook::EncryptionConfig;

    /// The repart definitions Kleinia installs with, as shipped in
    /// `distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/`.
    const KLEINIA_DEFINITIONS: [(&str, &str); 4] = [
        (
            "10-biosboot.conf",
            include_str!(
                "../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/10-biosboot.conf"
            ),
        ),
        (
            "20-efi.conf",
            include_str!(
                "../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/20-efi.conf"
            ),
        ),
        (
            "45-boot.conf",
            include_str!(
                "../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/45-boot.conf"
            ),
        ),
        (
            "50-root.conf",
            include_str!(
                "../../../distro/kleinia/runtime/usr/share/readymade/repart-cfgs/bootcwholedisk/50-root.conf"
            ),
        ),
    ];

    /// The definitions of [`KLEINIA_DEFINITIONS`] that are named in `names`, with `root` replacing
    /// the root partition when it is given.
    fn definitions(names: &[&str], root: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, contents) in KLEINIA_DEFINITIONS {
            if !names.contains(&name) {
                continue;
            }
            let contents = match (name, root) {
                ("50-root.conf", Some(root)) => root,
                _ => contents,
            };
            std::fs::write(dir.path().join(name), contents).unwrap();
        }
        dir
    }

    /// Every definition of [`KLEINIA_DEFINITIONS`].
    const ALL: [&str; 4] = [
        "10-biosboot.conf",
        "20-efi.conf",
        "45-boot.conf",
        "50-root.conf",
    ];

    fn playbook(disk_provisioner: DiskProvisioner) -> Playbook {
        Playbook {
            destination_disk: "/dev/nonexistent-readymade-destination".into(),
            encryption: None,
            disk_provisioner,
            filesystem_provisioner: None,
            postinstall: vec![],
        }
    }

    fn repart(dir: &Path) -> DiskProvisioner {
        DiskProvisioner::Repart(Repart {
            directory: dir.to_owned(),
            copy_source: None,
        })
    }

    #[test]
    fn the_definitions_kleinia_ships_boot_a_uefi_machine() {
        let dir = definitions(&ALL, None);

        let check = check_definitions(dir.path(), true, false);

        assert!(check.passed, "{:?}", check.detail);
        assert_eq!(check.id, "definitions");
    }

    #[test]
    fn a_uefi_machine_without_an_esp_partition_is_refused() {
        let dir = definitions(&["10-biosboot.conf", "45-boot.conf", "50-root.conf"], None);

        let uefi = check_definitions(dir.path(), true, false);
        assert!(!uefi.passed, "a UEFI machine without an ESP was accepted");
        assert!(
            uefi.detail.as_deref().is_some_and(|d| d.contains("ESP")),
            "{:?}",
            uefi.detail
        );

        let bios = check_definitions(dir.path(), false, false);
        assert!(
            bios.passed,
            "a BIOS machine with a BIOS-BOOT partition was refused: {:?}",
            bios.detail
        );
    }

    #[test]
    fn a_bios_machine_without_a_bios_boot_partition_is_refused() {
        let dir = definitions(&["20-efi.conf", "45-boot.conf", "50-root.conf"], None);

        let check = check_definitions(dir.path(), false, false);

        assert!(
            !check.passed,
            "a BIOS machine without a BIOS-BOOT partition was accepted"
        );
        assert!(
            check
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("BIOS-BOOT")),
            "{:?}",
            check.detail
        );
    }

    #[test]
    fn an_encrypted_partition_without_a_label_is_refused() {
        let root = KLEINIA_DEFINITIONS[3]
            .1
            .replacen("Label=root", "Encrypt=key-file", 1);
        let dir = definitions(&ALL, Some(&root));

        let check = check_definitions(dir.path(), true, false);

        assert!(
            !check.passed,
            "an encrypted partition without a label was accepted"
        );
        assert!(
            check
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("Label=")),
            "{:?}",
            check.detail
        );
    }

    #[test]
    fn two_root_partitions_are_refused() {
        let dir = definitions(&ALL, None);
        let second = KLEINIA_DEFINITIONS[3]
            .1
            .replacen("Label=root", "Label=root2", 1);
        std::fs::write(dir.path().join("60-root2.conf"), second).unwrap();

        let check = check_definitions(dir.path(), true, false);

        assert!(
            !check.passed,
            "a layout with two root partitions was accepted"
        );
        assert!(
            check
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("Type=root")),
            "{:?}",
            check.detail
        );
    }

    #[test]
    fn encryption_without_a_data_partition_is_refused() {
        // The boot partition is the only one with a filesystem, and it cannot be encrypted.
        let dir = definitions(&["10-biosboot.conf", "20-efi.conf", "45-boot.conf"], None);
        let root = "[Partition]\nType=root\nSizeMinBytes=10M\n";
        std::fs::write(dir.path().join("50-root.conf"), root).unwrap();

        let check = check_definitions(dir.path(), true, true);

        assert!(
            !check.passed,
            "a layout without a data partition was accepted for an encrypted installation"
        );
        assert!(
            check
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("no partition with a filesystem")),
            "{:?}",
            check.detail
        );
    }

    #[test]
    fn a_disk_without_headroom_is_refused() {
        let image = 8 * 1024 * 1024 * 1024;

        let too_small = space_for(Some(image + HEADROOM - 1), Some(image), &[]);
        assert!(!too_small.passed, "a disk one byte short was accepted");

        let exact = space_for(Some(image + HEADROOM), Some(image), &[]);
        assert!(
            exact.passed,
            "a disk with the headroom the installation needs was refused: {:?}",
            exact.detail
        );
    }

    #[test]
    fn the_partitions_of_the_installation_widen_the_space_it_needs() {
        let partitions = [
            Partition {
                size_max_bytes: bytesize::ByteSize::mib(512),
                ..Partition::default()
            },
            Partition {
                size_max_bytes: bytesize::ByteSize::gib(2),
                ..Partition::default()
            },
        ];
        let image = 8 * 1024 * 1024 * 1024;
        let needed = image + HEADROOM + 512 * 1024 * 1024 + 2 * 1024 * 1024 * 1024;

        assert!(!space_for(Some(needed - 1), Some(image), &partitions).passed);
        assert!(space_for(Some(needed), Some(image), &partitions).passed);
    }

    #[test]
    fn an_unknown_image_size_skips_the_space_check() {
        let check = space_for(Some(1024), None, &[]);

        assert!(check.passed, "{:?}", check.detail);
        assert!(
            check
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("unknown")),
            "{:?}",
            check.detail
        );
    }

    #[test]
    fn the_required_tools_follow_the_playbook() {
        let playbook = Playbook {
            destination_disk: "/dev/nonexistent-readymade-destination".into(),
            encryption: Some(EncryptionConfig {
                tpm: false,
                encryption_key: "not a real passphrase".to_owned(),
            }),
            disk_provisioner: repart(Path::new("/nonexistent/definitions")),
            filesystem_provisioner: Some(FileSystemProvisioner::Bootc(Bootc {
                imgref: "containers-storage:ghcr.io/kleinia-os/kleinia:testing".to_owned(),
                target_imgref: None,
                enforce_sigpolicy: false,
                kargs: vec![],
                args: vec![],
            })),
            postinstall: vec![],
        };

        assert_eq!(
            required_tools(&playbook),
            ["bootc", "cryptsetup", "podman", "systemd-repart", "umount"],
            "the tools of a bootc installation into a local image are not the ones it calls"
        );

        let mut remote = playbook;
        remote.encryption = None;
        remote.filesystem_provisioner = None;
        assert_eq!(
            required_tools(&remote),
            ["systemd-repart", "umount"],
            "a repart installation that copies no image needs more than repart itself"
        );

        let missing = missing_tools(&["umount", "cryptsetup"], |tool| tool == "umount");
        assert_eq!(missing, ["cryptsetup"]);
    }

    #[test]
    fn a_playbook_without_a_copy_source_has_no_image_checks() {
        let playbook = playbook(repart(Path::new("/nonexistent/definitions")));

        let (image, size) = image_check(&playbook);
        assert!(image.passed, "{:?}", image.detail);
        assert_eq!(size, None);

        let layout = image_layout_check(&playbook);
        assert!(layout.passed, "{:?}", layout.detail);
    }
}
