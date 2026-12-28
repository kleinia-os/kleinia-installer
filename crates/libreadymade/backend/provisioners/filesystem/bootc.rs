use crate::{
    backend::{mounts::generate_cryptdata, provisioners::filesystem::FileSystemProvisionerModule},
    prelude::*,
};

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
    /// # Errors
    ///
    /// Returns an error if `bootc install to-filesystem` fails to run or exits unsuccessfully.
    #[allow(clippy::unwrap_in_result, clippy::needless_pass_by_value)]
    pub fn bootc_copy(&self, target_root: &Path, cryptdata: Option<CryptData>) -> Result<()> {
        let imgref = &self.imgref;
        let target_imgref = &self.target_imgref;
        let enforce_sigpolicy = &self.enforce_sigpolicy;
        let args = &self.args;

        tracing::info!(
            imgref = %imgref,
            target_root = %target_root.display(),
            "Running `bootc install to-filesystem`"
        );

        let bootc_result = std::process::Command::new("bootc")
            .args(["install", "to-filesystem", "--source-imgref", imgref])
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
