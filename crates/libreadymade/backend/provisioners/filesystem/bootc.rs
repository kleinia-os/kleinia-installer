use crate::{
    backend::{mounts::generate_cryptdata, provisioners::filesystem::FileSystemProvisionerModule},
    prelude::*,
};

/// The device a filesystem is mounted from, from the output of
/// `findmnt --noheadings --output SOURCE <mountpoint>`.
///
/// `findmnt` appends the subvolume to the source of a `btrfs` mount, as in `/dev/vda4[/]`, which no
/// tool that takes a device accepts, so the suffix is dropped.
fn source_device(stdout: &[u8]) -> Option<String> {
    let source = String::from_utf8_lossy(stdout);
    let source = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let device = source.split_once('[').map_or(source, |(device, _)| device);
    (!device.is_empty()).then(|| device.to_owned())
}

/// The UUID of a filesystem, from the output of
/// `blkid -c /dev/null -o value -s UUID <device>`.
///
/// The output is empty when the device carries no filesystem `blkid` recognises.
fn uuid_of_blkid(stdout: &[u8]) -> Option<String> {
    let uuid = String::from_utf8_lossy(stdout);
    let uuid = uuid.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(uuid.to_owned())
}

/// Run `command` with `args` and return its standard output.
///
/// # Errors
///
/// Returns an error if `command` cannot be run or exits unsuccessfully.
fn run_command(command: &str, args: &[&str]) -> Result<Vec<u8>> {
    let output = std::process::Command::new(command)
        .args(args)
        .output()
        .wrap_err_with(|| format!("Failed to run `{command}`"))?;
    if !output.status.success() {
        bail!(
            "`{command} {}` failed with {:?}: {}",
            args.join(" "),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

/// The mount specification of the target root filesystem, in the form `bootc` wants for
/// `--root-mount-spec`: `UUID=<uuid>`.
///
/// The UUID is read from the superblock of the device that backs `target_root`, through a
/// `blkid` process of its own, and never from the `UUID` column of the mount table, which is what
/// `bootc` falls back to when the option is absent. The partitions `systemd-repart` creates get
/// their UUIDs derived from the machine ID and therefore keep them across installations, while the
/// `libblkid` view of what a partition carries belongs to the process that already probed it. A
/// partition that held a LUKS container in an earlier run and is formatted as `btrfs` afresh in
/// this one is still a LUKS container for such a process, so the UUID it reports for the device is
/// the one of a container that no longer exists, and the `root=` argument written from it matches
/// no filesystem, which leaves the installed system in the initramfs emergency shell. A freshly
/// spawned `blkid` with the cache file turned off re-reads the superblock instead, so it reports
/// the filesystem that is on the device now. A `/dev/mapper` device of an encrypted installation is
/// where the UUID of the `btrfs` inside the container lives, so both kinds of installation read the
/// same value this way.
///
/// # Errors
///
/// Returns an error if the device of `target_root` or its UUID cannot be determined.
fn root_mount_spec_with(
    target_root: &Path,
    run: &dyn Fn(&str, &[&str]) -> Result<Vec<u8>>,
) -> Result<String> {
    let mountpoint = target_root.to_str().unwrap_or_default();
    let source_stdout = run(
        "findmnt",
        &["--noheadings", "--output", "SOURCE", mountpoint],
    )?;
    let device = source_device(&source_stdout).ok_or_else(|| {
        eyre!("Cannot determine the device of the filesystem mounted at {mountpoint}")
    })?;

    let uuid_stdout = run(
        "blkid",
        &["-c", "/dev/null", "-o", "value", "-s", "UUID", &device],
    )?;
    let uuid = uuid_of_blkid(&uuid_stdout)
        .ok_or_else(|| eyre!("Cannot read the UUID of {device} from its superblock"))?;

    Ok(format!("UUID={uuid}"))
}

/// See [`root_mount_spec_with`], which this reads the real system through.
fn root_mount_spec(target_root: &Path) -> Result<String> {
    root_mount_spec_with(target_root, &run_command)
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Bootc {
    pub imgref: String,
    pub target_imgref: Option<String>,
    pub enforce_sigpolicy: bool,
    pub kargs: Vec<String>,
    pub args: Vec<String>,
}

impl Bootc {
    /// Call bootc to copy the contents of the container into the target.
    ///
    /// The caller must verify that `self.copy_mode.is_bootc()`.
    ///
    /// The UUID of the target root filesystem is passed in as `--root-mount-spec` so that the
    /// `root=` argument of the boot loader entry is the filesystem that is on the device now; see
    /// [`root_mount_spec_with`] for why the value `bootc` arrives at on its own cannot be trusted.
    ///
    /// # Errors
    ///
    /// Returns an error if the UUID of the target root filesystem cannot be read, if
    /// `bootc install to-filesystem` fails to run or exits unsuccessfully.
    #[allow(clippy::unwrap_in_result, clippy::needless_pass_by_value)]
    pub fn bootc_copy(&self, target_root: &Path, cryptdata: Option<CryptData>) -> Result<()> {
        let imgref = &self.imgref;
        let target_imgref = &self.target_imgref;
        let enforce_sigpolicy = &self.enforce_sigpolicy;
        let args = &self.args;
        let mount_spec = root_mount_spec(target_root)?;

        tracing::info!(
            imgref = %imgref,
            target_root = %target_root.display(),
            %mount_spec,
            "Running `bootc install to-filesystem`"
        );

        let bootc_result = std::process::Command::new("bootc")
            .args(["install", "to-filesystem", "--source-imgref", imgref])
            .args(["--root-mount-spec", &mount_spec])
            .args(
                (cryptdata.iter())
                    .flat_map(|data| data.cmdline_opts.iter().flat_map(|opt| ["--karg", opt])),
            )
            .arg(target_root)
            .args((target_imgref.iter()).flat_map(|a| ["--target-imgref", a]))
            .args(args.iter().flat_map(|e| ["--karg", e]))
            .args(enforce_sigpolicy.then_some("--enforce-container-sigpolicy"))
            .args(args.iter())
            .status();

        match bootc_result {
            Ok(status) => {
                if !status.success() {
                    bail!("bootc install failed with exit code {:?}", status.code());
                }
            }
            Err(e) => {
                bail!("failed to spawn bootc: {:?}", e);
            }
        }

        Ok(())
    }

    /// Bind `dir` onto itself, so that `bootc` sees it as a mount point of the target root.
    ///
    /// `bootc install to-filesystem` requires every directory of the target root to be a mount
    /// point, and a directory it cannot bind is one the installation cannot continue without.
    ///
    /// # Errors
    ///
    /// Returns an error if `mount --bind` cannot be run or exits unsuccessfully.
    fn self_bind(dir: &Path) -> Result<()> {
        let dir = dir.to_str().unwrap_or_default();
        let status = std::process::Command::new("mount")
            .args(["--bind", dir, dir])
            .status()
            .wrap_err_with(|| format!("Failed to run `mount --bind {dir}`"))?;
        if !status.success() {
            bail!("`mount --bind {dir}` failed with {:?}", status.code());
        }
        Ok(())
    }

    /// Unmount the temporary root `target` and everything the provisioning run mounted for it.
    ///
    /// This runs on the way out of the provisioning run, whether `bootc` succeeded or not, because
    /// the temporary root is deleted as soon as the run returns: a mount left pointing into it
    /// dangles, and the target partitions have to be free for the next attempt.
    ///
    /// `var_tmp_redirected` tells whether the live `/var/tmp` was replaced by a bind mount into
    /// `target`, which disappears with it and therefore has to come off before the recursive
    /// unmount.
    fn undo_target_mounts(mounts: &Mounts, target: &Path, var_tmp_redirected: bool) {
        if var_tmp_redirected
            && let Err(e) = std::process::Command::new("umount")
                .arg("/var/tmp")
                .status()
        {
            tracing::warn!("Failed to unmount the /var/tmp redirection: {e}");
        }
        if let Err(e) = mounts.umount_all(target) {
            tracing::warn!(
                "Failed to unmount the target partitions: {e}, unmounting the temporary root recursively"
            );
            let target_str = target.to_str().unwrap_or_default();
            if let Err(e) = std::process::Command::new("umount")
                .args(["-R", "-l", target_str])
                .status()
            {
                tracing::warn!("Failed to run `umount -R -l {target_str}`: {e}");
            }
        }
    }

    // This cleans up any folder that is not on the bootc whitelist from a bootc-installed filesystem
    fn bootc_cleanup(mountpoint: &Path) -> Result<()> {
        _ = std::fs::read_dir(mountpoint)?.try_for_each(|f| {
            let f = f?;
            match f.file_name().as_encoded_bytes() {
                b"boot" | b"ostree" | b"efi" | b".bootc-aleph.json" => {}
                _ => {
                    _ = if f.file_type()?.is_dir() {
                        std::fs::remove_dir_all(f.path())
                    } else {
                        std::fs::remove_file(f.path())
                    }
                }
            }
            std::io::Result::Ok(())
        });
        Ok(())
    }
}

impl FileSystemProvisionerModule for Bootc {
    fn run(&self, playbook: &crate::playbook::Playbook, mounts: &Mounts) -> Result<()> {
        let tmproot = tempfile::tempdir()?;
        let bootc_rootfs_mountpoint = tmproot.path();
        let mut sorted_mounts = mounts.clone();
        sorted_mounts.sort_mounts();

        // Everything mounted from here on is taken off again on the way out, whether `bootc` runs
        // to completion or not: the temporary root is deleted as soon as this function returns, so
        // a mount that still points into it is left dangling behind, and the target partitions
        // have to be free for the next attempt.
        let var_tmp_redirected = std::cell::Cell::new(false);
        scopeguard::defer! {
            Self::undo_target_mounts(mounts, bootc_rootfs_mountpoint, var_tmp_redirected.get());
        }

        sorted_mounts.mount_all(
            bootc_rootfs_mountpoint,
            playbook
                .encryption
                .as_ref()
                .map(|e| e.encryption_key.as_str()),
        )?;

        tracing::debug!(
            tmproot = %bootc_rootfs_mountpoint.display(),
            "Mounted the target partitions"
        );

        // Live env workaround: /var/tmp is on a tiny tmpfs; redirect it to
        // the target disk so bootc can stage image layers there
        let scratch = bootc_rootfs_mountpoint.join("var/tmp");
        std::fs::create_dir_all(&scratch)?;
        let scratch_str = scratch.to_str().unwrap_or_default();
        let vt_status = std::process::Command::new("mount")
            .args(["--bind", scratch_str, "/var/tmp"])
            .status();
        var_tmp_redirected.set(vt_status.is_ok_and(|status| status.success()));
        tracing::debug!(
            redirected = var_tmp_redirected.get(),
            "Redirected /var/tmp onto the target disk for bootc"
        );

        // Live env workaround: bind /dev into target (bootc needs device nodes)
        let devdir = bootc_rootfs_mountpoint.join("dev");
        std::fs::create_dir_all(&devdir)?;
        let devdir_str = devdir.to_str().unwrap_or_default();
        let dev_status = std::process::Command::new("mount")
            .args(["--rbind", "/dev", devdir_str])
            .status();
        tracing::debug!(?dev_status, "Bound /dev into the target root");
        // The live /dev is shared-propagation (systemd default): without
        // rslave below, unmounting anything under target/dev later (umount_all,
        // umount -R, cleanup) propagates back and unmounts the LIVE /dev/pts —
        // after which no new pty can be created in the live session
        // ("Failed to create pseudo terminal device"). rslave receives
        // propagation but never sends it back — same trick nspawn/docker use.
        let slave_status = std::process::Command::new("mount")
            .args(["--make-rslave", devdir_str])
            .status();
        if !slave_status.map_or(true, |s| s.success()) {
            bail!(
                "mount --make-rslave {} failed — refusing to continue without propagation isolation",
                devdir_str
            );
        }

        // Self-bind non-mountpoint dirs (bootc requires only mount points)
        if let Ok(entries) = std::fs::read_dir(bootc_rootfs_mountpoint) {
            for entry in entries.filter_map(std::result::Result::ok) {
                let path = entry.path();
                if path.is_dir() {
                    Self::self_bind(&path)?;
                }
            }
        }

        self.bootc_copy(bootc_rootfs_mountpoint, generate_cryptdata(mounts)?)?;

        Ok(())
    }

    fn cleanup(&self, playbook: &crate::playbook::Playbook, mounts: &Mounts) -> Result<()> {
        let tmproot = tempfile::tempdir()?;
        let bootc_rootfs_mountpoint = tmproot.path();
        let mut sorted_mounts = mounts.clone();
        sorted_mounts.sort_mounts();
        sorted_mounts.mount_all(
            bootc_rootfs_mountpoint,
            playbook
                .encryption
                .as_ref()
                .map(|e| e.encryption_key.as_str()),
        )?;
        Self::bootc_cleanup(bootc_rootfs_mountpoint)?;
        crate::cmd!("sync" => |_| bail!("`sync` failed"));
        crate::cmd!("umount" [["-R"], [bootc_rootfs_mountpoint]] => |_| bail!("umount -R {bootc_rootfs_mountpoint:?} failed"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{root_mount_spec_with, source_device, uuid_of_blkid};
    use crate::prelude::*;
    use std::cell::RefCell;

    /// A stand-in for [`super::run_command`] that records the commands it was given and answers
    /// with canned output, or with the error a failing command would return.
    fn canned<'a>(
        findmnt_stdout: &'a [u8],
        blkid_stdout: &'a [u8],
        calls: &'a RefCell<Vec<(String, Vec<String>)>>,
    ) -> impl Fn(&str, &[&str]) -> Result<Vec<u8>> + 'a {
        move |command, args| {
            calls.borrow_mut().push((
                command.to_owned(),
                args.iter().map(|arg| (*arg).to_owned()).collect(),
            ));
            match command {
                "findmnt" => Ok(findmnt_stdout.to_owned()),
                "blkid" => Ok(blkid_stdout.to_owned()),
                other => Err(eyre!("unexpected command {other}")),
            }
        }
    }

    #[test]
    fn builds_the_mount_spec_from_the_device_of_the_target_root() -> Result<()> {
        let calls = RefCell::new(Vec::new());
        let run = canned(
            b"/dev/vda4[/]\n",
            b"1b2c3d4e-0000-4000-8000-0123456789ab\n",
            &calls,
        );
        let spec = root_mount_spec_with(Path::new("/tmp/rmd-xyz"), &run)?;

        assert_eq!(spec, "UUID=1b2c3d4e-0000-4000-8000-0123456789ab");
        let calls = calls.borrow();
        assert_eq!(calls[0].0, "findmnt");
        assert_eq!(
            calls[0].1,
            ["--noheadings", "--output", "SOURCE", "/tmp/rmd-xyz"]
        );
        assert_eq!(calls[1].0, "blkid");
        assert_eq!(
            calls[1].1,
            ["-c", "/dev/null", "-o", "value", "-s", "UUID", "/dev/vda4"]
        );
        Ok(())
    }

    #[test]
    fn reads_the_uuid_of_an_encrypted_root_from_the_mapper_device() -> Result<()> {
        let calls = RefCell::new(Vec::new());
        let run = canned(
            b"/dev/mapper/root\n",
            b"1b2c3d4e-0000-4000-8000-0123456789ab",
            &calls,
        );
        let spec = root_mount_spec_with(Path::new("/tmp/rmd-xyz"), &run)?;

        assert_eq!(spec, "UUID=1b2c3d4e-0000-4000-8000-0123456789ab");
        assert_eq!(calls.borrow()[1].1[6], "/dev/mapper/root");
        Ok(())
    }

    #[test]
    fn rejects_an_unknown_device_of_the_target_root() {
        let calls = RefCell::new(Vec::new());
        let run = canned(b"", b"1b2c3d4e-0000-4000-8000-0123456789ab\n", &calls);
        let result = root_mount_spec_with(Path::new("/tmp/rmd-xyz"), &run);

        assert!(result.is_err(), "{result:?}");
        assert_eq!(
            calls.borrow().len(),
            1,
            "blkid must not run without a device"
        );
    }

    #[test]
    fn rejects_a_device_without_a_uuid_instead_of_letting_bootc_pick_one() {
        let calls = RefCell::new(Vec::new());
        for stdout in [&b""[..], b"\n", b"  \n"] {
            let run = canned(b"/dev/vda4\n", stdout, &calls);
            let result = root_mount_spec_with(Path::new("/tmp/rmd-xyz"), &run);
            assert!(result.is_err(), "{result:?} for {stdout:?}");
        }
    }

    #[test]
    fn propagates_a_failing_lookup() {
        let run =
            |_: &str, _: &[&str]| -> Result<Vec<u8>> { Err(eyre!("findmnt is not installed")) };
        let result = root_mount_spec_with(Path::new("/tmp/rmd-xyz"), &run);

        assert_eq!(result.unwrap_err().to_string(), "findmnt is not installed");
    }

    #[test]
    fn strips_the_subvolume_that_findmnt_appends_to_a_btrfs_source() {
        assert_eq!(
            source_device(b"/dev/vda4[/]\n").as_deref(),
            Some("/dev/vda4")
        );
        assert_eq!(
            source_device(b"/dev/mapper/root\n").as_deref(),
            Some("/dev/mapper/root")
        );
        assert_eq!(source_device(b"\n  \n").as_deref(), None);
        assert_eq!(source_device(b"[/]\n").as_deref(), None);
    }

    #[test]
    fn takes_the_first_uuid_blkid_prints() {
        assert_eq!(
            uuid_of_blkid(b"  1b2c3d4e-0000-4000-8000-0123456789ab \n").as_deref(),
            Some("1b2c3d4e-0000-4000-8000-0123456789ab")
        );
        assert_eq!(uuid_of_blkid(b"\n").as_deref(), None);
    }

    /// Reads a UUID out of the superblock of a real block device, which needs the privilege to read
    /// device nodes and only a machine that has a filesystem mounted from one can pass; the first
    /// mounted block device that answers is used.
    #[test]
    #[ignore = "needs a mounted block device this user may read, so run it as root on a real host"]
    fn reads_the_uuid_of_a_mounted_block_device() -> Result<()> {
        let mounts = std::fs::read_to_string("/proc/mounts")?;
        let mountpoint = mounts
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let source = fields.next()?;
                let target = fields.next()?;
                source.starts_with("/dev/").then(|| target.to_owned())
            })
            .find(|target| super::root_mount_spec(Path::new(target)).is_ok())
            .ok_or_else(|| eyre!("no mounted block device carries a UUID on this machine"))?;

        let spec = super::root_mount_spec(Path::new(&mountpoint))?;
        tracing::info!(%mountpoint, %spec, "Read a UUID from a superblock");
        assert_eq!(spec.matches("UUID=").count(), 1, "{spec}");
        assert!(spec.len() > "UUID=".len() + 8, "{spec}");
        Ok(())
    }
}
