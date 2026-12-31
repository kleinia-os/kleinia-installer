use crate::{
    backend::{mounts::generate_cryptdata, provisioners::filesystem::FileSystemProvisionerModule},
    prelude::*,
};
use std::ffi::OsString;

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

/// A stand-in for [`run_command`]: runs `command` with `args` and returns its standard output.
type Runner<'a> = &'a dyn Fn(&str, &[&str]) -> Result<Vec<u8>>;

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
fn root_mount_spec_with(target_root: &Path, run: Runner<'_>) -> Result<String> {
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
    /// Kernel arguments of the installed system, each one passed to `bootc` as an `--karg`.
    pub kargs: Vec<String>,
    /// Options of `bootc install to-filesystem`, passed on unchanged and exactly once. The target
    /// root is the only positional argument that command accepts, so every entry has to be an
    /// option, and `bootc` rejects the call otherwise.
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
        let mount_spec = root_mount_spec(target_root)?;

        // The arguments carry image references, UUIDs and `rd.luks.name`/`rd.luks.options` only, so
        // they can be logged as they are: the passphrase travels to `systemd-repart` and `bootc`
        // through the key file, never on a command line.
        let argv = self.install_args(&mount_spec, cryptdata.as_ref(), target_root);

        tracing::info!(
            imgref = %self.imgref,
            target_root = %target_root.display(),
            %mount_spec,
            ?argv,
            "Running `bootc install to-filesystem`"
        );

        let bootc_result = std::process::Command::new("bootc").args(&argv).status();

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

    /// The arguments of the `bootc install to-filesystem` call that copies the image into the
    /// target, in the order `bootc` receives them.
    ///
    /// `bootc` takes no global options, and `install` takes none either, so the call is the
    /// subcommand, its options and the one positional argument it accepts, the target root.
    /// Options may stand anywhere on that command line; the order here is a convention of this
    /// method:
    ///
    /// - `self.args` come first, unchanged and once each. They are options of `install
    ///   to-filesystem` that the configuration asks for verbatim, so the options this method adds
    ///   follow them, and neither side repeats the other by accident.
    /// - the source image and the root mount specification follow. The specification is read from
    ///   the superblock of the target (see [`root_mount_spec_with`]) and has to describe the
    ///   filesystem that is on the device now, so it is never left to a configured argument. The
    ///   kernel arguments that let the installed system unlock an encrypted root come next, as
    ///   `--karg` pairs.
    /// - the target root, the target image reference, `self.kargs` as further `--karg` pairs and
    ///   the signature policy switch close the call.
    fn install_args(
        &self,
        mount_spec: &str,
        cryptdata: Option<&CryptData>,
        target_root: &Path,
    ) -> Vec<OsString> {
        let mut argv = vec![OsString::from("install"), OsString::from("to-filesystem")];
        argv.extend(self.args.iter().map(OsString::from));
        argv.extend([
            OsString::from("--source-imgref"),
            OsString::from(&self.imgref),
            OsString::from("--root-mount-spec"),
            OsString::from(mount_spec),
        ]);
        argv.extend(
            cryptdata
                .into_iter()
                .flat_map(|data| data.cmdline_opts.iter())
                .flat_map(|opt| [OsString::from("--karg"), OsString::from(opt)]),
        );
        argv.push(target_root.as_os_str().to_owned());
        argv.extend(
            self.target_imgref
                .iter()
                .flat_map(|imgref| [OsString::from("--target-imgref"), OsString::from(imgref)]),
        );
        argv.extend(
            self.kargs
                .iter()
                .flat_map(|karg| [OsString::from("--karg"), OsString::from(karg)]),
        );
        if self.enforce_sigpolicy {
            argv.push(OsString::from("--enforce-container-sigpolicy"));
        }
        argv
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

    /// The mount points of `mountinfo` that are `target` itself or lie below it, deepest first.
    ///
    /// `/proc/self/mountinfo` holds the mount point of a line in its fifth field, the fields
    /// before it being the mount and parent IDs, the device and the root within the filesystem.
    /// A mount point is compared as it is written there: a mount below the temporary root is one
    /// the run mounted for it, and those are directories of the playbook, which hold none of the
    /// characters that mountinfo escapes as an octal value in a field.
    ///
    /// Deepest first is the order to unmount in: a mount point inside another has the longer path
    /// of the two, and taking the parent off first leaves the child pointing into the removed
    /// temporary root.
    fn mountpoints_below(mountinfo: &str, target: &Path) -> Vec<String> {
        let mut mountpoints: Vec<String> = mountinfo
            .lines()
            .filter_map(|line| line.split(' ').nth(4))
            .filter(|mountpoint| Path::new(mountpoint).starts_with(target))
            .map(str::to_owned)
            .collect();
        mountpoints.sort_by_key(|mountpoint| std::cmp::Reverse(mountpoint.len()));
        mountpoints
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
            // The error of `umount` names its cause but not the mount point it was about, so the
            // mount points that are still up are read out of the mount table and logged with it:
            // they are what the recursive unmount below has to take off.
            let leftover = match std::fs::read_to_string("/proc/self/mountinfo") {
                Ok(mountinfo) => Self::mountpoints_below(&mountinfo, target),
                Err(e) => {
                    tracing::warn!(
                        "Failed to read /proc/self/mountinfo to name the mounts left behind: {e}"
                    );
                    Vec::new()
                }
            };
            let target_str = target.to_str().unwrap_or_default();
            tracing::warn!(
                "Failed to unmount the target partitions: {e}, {}, unmounting the temporary root {target_str} recursively",
                if leftover.is_empty() {
                    "the mount table shows nothing left below it".to_owned()
                } else {
                    format!("still mounted below it: {}", leftover.join(", "))
                }
            );
            match std::process::Command::new("umount")
                .args(["-R", "-l", target_str])
                .status()
            {
                Ok(status) if status.success() => {
                    tracing::warn!("Unmounted the temporary root {target_str} recursively");
                }
                Ok(status) => tracing::error!(
                    "`umount -R -l {target_str}` failed with {:?}, the temporary root may still be mounted",
                    status.code()
                ),
                Err(e) => tracing::error!(
                    "Failed to run `umount -R -l {target_str}`: {e}, the temporary root may still be mounted"
                ),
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
    use super::{Bootc, root_mount_spec_with, source_device, uuid_of_blkid};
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

    /// The mount points a failed unmount of the temporary root leaves behind are read back out of
    /// the mount table, deepest first. The sample is the shape of a real `/proc/self/mountinfo`:
    /// the mount point is the fifth field, and no mount point outside the temporary root belongs
    /// to it.
    #[test]
    fn names_the_mounts_below_the_temporary_root_deepest_first() {
        let mountinfo = "\
44 1 254:1 / / rw,relatime shared:1 - ext4 /dev/vda1 rw
77 44 254:2 / /tmp/rmd-4JdK2x rw,relatime shared:2 - btrfs /dev/vda3 rw
78 77 254:2 /subvol/var /tmp/rmd-4JdK2x/var rw,relatime shared:3 - btrfs /dev/vda3 rw
79 78 254:3 / /tmp/rmd-4JdK2x/var/tmp rw,relatime shared:4 - ext4 /dev/vda4 rw
80 44 254:9 / /tmp/rmd-keep rw,relatime shared:5 - ext4 /dev/vdb1 rw
";
        assert_eq!(
            Bootc::mountpoints_below(mountinfo, Path::new("/tmp/rmd-4JdK2x")),
            [
                "/tmp/rmd-4JdK2x/var/tmp",
                "/tmp/rmd-4JdK2x/var",
                "/tmp/rmd-4JdK2x"
            ]
        );
        assert!(Bootc::mountpoints_below(mountinfo, Path::new("/tmp/rmd-absent")).is_empty());
    }

    const SPEC: &str = "UUID=1b2c3d4e-0000-4000-8000-0123456789ab";
    const LUKS_KARG: &str = "rd.luks.name=1b2c3d4e-0000-4000-8000-0123456789ab=root";

    fn bootc(kargs: &[&str], args: &[&str]) -> Bootc {
        Bootc {
            imgref: "containers-storage:ghcr.io/kleinia-os/kleinia:testing".to_owned(),
            target_imgref: Some("ghcr.io/kleinia-os/kleinia:testing".to_owned()),
            enforce_sigpolicy: true,
            kargs: kargs.iter().map(|karg| (*karg).to_owned()).collect(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }

    fn cryptdata() -> CryptData {
        CryptData {
            cmdline_opts: vec![LUKS_KARG.to_owned()],
            ..Default::default()
        }
    }

    #[test]
    fn passes_bootc_args_once_as_options_and_kargs_as_karg() {
        let argv = bootc(
            &["quiet", "console=tty0"],
            &["--disable-selinux", "--stateroot", "probe"],
        )
        .install_args(SPEC, Some(&cryptdata()), Path::new("/tmp/rmd-xyz"));

        assert_eq!(
            argv,
            [
                "install",
                "to-filesystem",
                "--disable-selinux",
                "--stateroot",
                "probe",
                "--source-imgref",
                "containers-storage:ghcr.io/kleinia-os/kleinia:testing",
                "--root-mount-spec",
                SPEC,
                "--karg",
                LUKS_KARG,
                "/tmp/rmd-xyz",
                "--target-imgref",
                "ghcr.io/kleinia-os/kleinia:testing",
                "--karg",
                "quiet",
                "--karg",
                "console=tty0",
                "--enforce-container-sigpolicy",
            ]
        );

        // Each configured option is passed once, and none of them ends up as a kernel argument.
        let options = ["--disable-selinux", "--stateroot", "probe"];
        let text = argv
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect_vec();
        for option in options {
            assert_eq!(
                text.iter().filter(|arg| **arg == option).count(),
                1,
                "{option}"
            );
        }
        for pair in text.windows(2) {
            assert!(
                pair[0] != "--karg" || !options.contains(&pair[1].as_str()),
                "a configured option became a kernel argument: {pair:?}"
            );
        }
    }

    #[test]
    fn empty_bootc_args_and_kargs_leave_the_command_line_as_it_is() {
        let argv = bootc(&[], &[]).install_args(SPEC, None, Path::new("/tmp/rmd-xyz"));
        assert_eq!(
            argv,
            [
                "install",
                "to-filesystem",
                "--source-imgref",
                "containers-storage:ghcr.io/kleinia-os/kleinia:testing",
                "--root-mount-spec",
                SPEC,
                "/tmp/rmd-xyz",
                "--target-imgref",
                "ghcr.io/kleinia-os/kleinia:testing",
                "--enforce-container-sigpolicy",
            ]
        );

        let argv =
            bootc(&[], &[]).install_args(SPEC, Some(&cryptdata()), Path::new("/tmp/rmd-xyz"));
        assert_eq!(
            argv,
            [
                "install",
                "to-filesystem",
                "--source-imgref",
                "containers-storage:ghcr.io/kleinia-os/kleinia:testing",
                "--root-mount-spec",
                SPEC,
                "--karg",
                LUKS_KARG,
                "/tmp/rmd-xyz",
                "--target-imgref",
                "ghcr.io/kleinia-os/kleinia:testing",
                "--enforce-container-sigpolicy",
            ]
        );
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
