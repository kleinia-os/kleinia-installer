use super::{FailurePoint, InstallEvent, InstallFailure, InstallRequest};
use crate::cfg::{CopyMode, InstallationType};
use crate::prelude::*;
use ipc_channel::{IpcError, ipc::IpcOneShotServer};
use libreadymade::{
    backend::{
        postinstall::{Module, hostname, language},
        provisioners::{
            DiskProvisioner, FileSystemProvisioner,
            disk::{manual::Manual, repart::Repart},
            filesystem::{Bootc, Copy},
        },
    },
    consts::{LIVE_BASE, ROOTFS_BASE},
    playbook::{EncryptionConfig, Phase, Playbook, PlaybookProgress},
};
use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::Duration,
};

/// How many of the last lines the installer printed end up in the failure report.
const REPORT_LINES: usize = 400;

/// How long to wait for messages still in flight once the installer has exited.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Run the installation and wait for it to end.
pub fn install(
    request: &InstallRequest,
    on_event: impl Fn(InstallEvent) + Send + 'static,
) -> Result<(), InstallFailure> {
    let playbook = to_playbook(request).map_err(|err| InstallFailure {
        point: FailurePoint::NotStarted,
        report: format!("{err:?}"),
    })?;
    on_event(InstallEvent::Plan(playbook.phases()));
    run_as_root(&playbook, on_event)
}

fn to_playbook(request: &InstallRequest) -> Result<Playbook> {
    let InstallRequest {
        state,
        config,
        custom_mounts,
    } = request;
    let destination_disk = state
        .destination_disk
        .as_ref()
        .ok_or_eyre("No destination disk selected")?
        .devpath
        .clone();
    let installation_type = state
        .installation_type
        .ok_or_eyre("No installation type selected")?;

    let encryption = if state.encrypt {
        Some(EncryptionConfig {
            tpm: state.tpm,
            encryption_key: state
                .encryption_key
                .clone()
                .ok_or_eyre("Encryption was enabled but no passphrase was provided")?,
        })
    } else {
        None
    };

    let bootc = || -> Result<_> {
        Ok(FileSystemProvisioner::Bootc(Bootc {
            imgref: config.to_bootc_copy_source().ok_or_eyre(
                "Bootc copy mode selected but no source image reference is configured",
            )?,
            target_imgref: config.to_bootc_target_copy_source(),
            enforce_sigpolicy: config.install.bootc_enforce_sigpolicy,
            kargs: config.install.bootc_kargs.clone().unwrap_or_default(),
            args: config.install.bootc_args.clone().unwrap_or_default(),
        }))
    };

    let (disk_provisioner, filesystem_provisioner) =
        match (installation_type, config.install.copy_mode) {
            (InstallationType::DualBoot(_), _) => {
                bail!("Dual boot installation is not supported by the playbook");
            }
            (InstallationType::Custom, copy_mode) => {
                let mounts = custom_mounts
                    .clone()
                    .filter(|mounts| !mounts.0.is_empty())
                    .ok_or_eyre(
                        "Custom installation selected but no mount targets were configured",
                    )?;
                (
                    DiskProvisioner::Manual(Manual { mounts }),
                    Some(match copy_mode {
                        CopyMode::Bootc => bootc()?,
                        CopyMode::Repart => FileSystemProvisioner::Copy(Copy {
                            copy_source: determine_copy_source(),
                        }),
                    }),
                )
            }
            (
                InstallationType::WholeDisk | InstallationType::ChromebookInstall,
                CopyMode::Bootc,
            ) => (
                DiskProvisioner::Repart(Repart {
                    directory: installation_type.cfgdir(true),
                    copy_source: None,
                }),
                Some(bootc()?),
            ),
            (
                InstallationType::WholeDisk | InstallationType::ChromebookInstall,
                CopyMode::Repart,
            ) => (
                DiskProvisioner::Repart(Repart {
                    directory: installation_type.cfgdir(false),
                    copy_source: Some(PathBuf::from(determine_copy_source())),
                }),
                None,
            ),
        };

    Ok(Playbook {
        destination_disk,
        encryption,
        disk_provisioner,
        filesystem_provisioner,
        postinstall: with_hostname(
            &with_language(&config.postinstall, state.lang.as_deref()),
            state.hostname.as_deref(),
        ),
    })
}

/// The post-install modules with the language the user picked in the interface.
///
/// The system being installed has to end up with the same locale as the installer, whether or not
/// the configuration lists a `Language` module: an existing one is overwritten and a missing one is
/// appended at the end, so nothing else about the configured order changes.
fn with_language(postinstall: &[Module], lang: Option<&str>) -> Vec<Module> {
    let mut modules = postinstall.to_vec();
    let Some(lang) = lang else {
        return modules;
    };
    let module = Module::Language(language::Language {
        lang: lang.to_owned(),
    });
    match modules
        .iter_mut()
        .find(|configured| matches!(configured, Module::Language(_)))
    {
        Some(configured) => *configured = module,
        None => modules.push(module),
    }
    modules
}

/// The post-install modules with the host name the user typed in the interface.
///
/// Leaving the name empty is a choice of its own: no `Hostname` module is added then, and the
/// installed system keeps whatever default host name it brings.
fn with_hostname(postinstall: &[Module], name: Option<&str>) -> Vec<Module> {
    let mut modules = postinstall.to_vec();
    let Some(name) = name else {
        return modules;
    };
    let module = Module::Hostname(hostname::Hostname {
        name: name.to_owned(),
    });
    match modules
        .iter_mut()
        .find(|configured| matches!(configured, Module::Hostname(_)))
    {
        Some(configured) => *configured = module,
        None => modules.push(module),
    }
    modules
}

fn determine_copy_source() -> String {
    const FALLBACK: &str = "/mnt/live-base";

    std::env::var("REPART_COPY_SOURCE").unwrap_or_else(|_| {
        if std::fs::metadata(ROOTFS_BASE)
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            tracing::info!("Using {ROOTFS_BASE} as copy source");
            ROOTFS_BASE.to_owned()
        } else {
            match mount_live_base(LIVE_BASE) {
                Ok(path) => {
                    let path = path.to_string_lossy().to_string();
                    tracing::info!("Mounted live-base at {path}");
                    path
                }
                Err(err) => {
                    tracing::warn!(
                        "Failed to mount `{LIVE_BASE}`, using `{FALLBACK}` as copy source anyway... ({err})"
                    );
                    FALLBACK.to_owned()
                }
            }
        }
    })
}

fn mount_live_base(dev: &str) -> std::io::Result<PathBuf> {
    const MOUNTPOINT: &str = "/mnt/live-base";
    std::fs::create_dir_all(MOUNTPOINT)?;
    let status = Command::new("mount").arg(dev).arg(MOUNTPOINT).status()?;
    if !status.success() {
        return Err(std::io::Error::other(format!(
            "mount returned status {status}"
        )));
    }
    Ok(Path::new(MOUNTPOINT).to_path_buf())
}

/// Hand the playbook to a privileged copy of this program.
fn run_as_root(
    playbook: &Playbook,
    on_event: impl Fn(InstallEvent) + Send + 'static,
) -> Result<(), InstallFailure> {
    let not_started = |err: color_eyre::Report| InstallFailure {
        point: FailurePoint::NotStarted,
        report: format!("{err:?}"),
    };

    let (server, channel_id) = IpcOneShotServer::new().map_err(|err| not_started(err.into()))?;
    let phase = Arc::new(Mutex::new(None));
    let progress_done = watch_progress(server, Arc::clone(&phase), on_event);

    let playbook = serde_json::to_vec(playbook).map_err(|err| not_started(err.into()))?;
    let mut child = root_command(&channel_id)
        .map_err(not_started)?
        .spawn()
        .map_err(|err| not_started(eyre!(err).wrap_err("cannot run pkexec")))?;

    let stderr = child.stderr.take().map(tee_stderr);
    // dropping stdin at the end of the statement closes it, which the installer waits for
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(&playbook));

    let status = child.wait().map_err(|err| InstallFailure {
        point: FailurePoint::Unknown,
        report: format!("{err:?}"),
    })?;
    // the channel closes when the installer exits, unless it never got as far as opening it
    let drained = progress_done.recv_timeout(DRAIN_TIMEOUT);
    tracing::debug!(?status, ?drained, "The installer exited");

    if status.success() {
        return Ok(());
    }

    let output = stderr.map(|lines| lines.recv_timeout(DRAIN_TIMEOUT).unwrap_or_default());
    let phase = *phase.lock().unwrap_or_else(PoisonError::into_inner);
    Err(InstallFailure {
        point: failure_point(phase, status.code()),
        report: [
            Some(format!("The installer stopped: {status}")),
            written
                .err()
                .map(|err| format!("The installation plan could not be sent: {err}")),
            output,
        ]
        .into_iter()
        .flatten()
        .join("\n\n"),
    })
}

fn root_command(channel_id: &str) -> Result<Command> {
    let mut command = Command::new("pkexec");
    command
        .args(["systemd-inhibit", "--who=Readymade", "--why=Installing OS"])
        .arg(std::env::current_exe()?)
        .args(["--non-interactive", channel_id])
        .args(
            std::env::vars()
                .filter(|(key, _)| key.starts_with("REPART_") || key.starts_with("READYMADE_"))
                .map(|(key, value)| format!("{key}={value}")),
        )
        .arg("RUST_BACKTRACE=full")
        .arg("NO_COLOR=1")
        .arg(format!(
            "READYMADE_LOG={}",
            std::env::var("READYMADE_LOG").as_deref().unwrap_or("info")
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped());
    Ok(command)
}

/// Forward progress messages and remember the phase. The returned channel gets a message once the
/// installer closes its end.
fn watch_progress(
    server: IpcOneShotServer<PlaybookProgress>,
    phase: Arc<Mutex<Option<Phase>>>,
    on_event: impl Fn(InstallEvent) + Send + 'static,
) -> mpsc::Receiver<()> {
    let (done, progress_done) = mpsc::channel();
    std::thread::spawn(move || {
        let (receiver, first) = match server.accept() {
            Ok(connection) => connection,
            Err(err) => {
                tracing::error!("Failed to accept the connection of the installer: {err:?}");
                return;
            }
        };
        let mut next = Ok(first);
        loop {
            match next {
                Ok(progress) => {
                    if let PlaybookProgress::Phase(current) = &progress {
                        *phase.lock().unwrap_or_else(PoisonError::into_inner) = Some(*current);
                    }
                    on_event(event_of(progress));
                }
                Err(IpcError::Disconnected) => break,
                Err(err) => {
                    tracing::error!("Failed to receive progress from the installer: {err:?}");
                    break;
                }
            }
            next = receiver.recv();
        }
        if done.send(()).is_err() {
            tracing::debug!("The installer had already been given up on");
        }
    });
    progress_done
}

/// Pass the output on to our own stderr and keep the end of it. The lines are sent once the
/// output closes.
fn tee_stderr(stderr: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut tail = VecDeque::with_capacity(REPORT_LINES);
        for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line).into_owned();
            eprintln!("{line}");
            if tail.len() == REPORT_LINES {
                tail.pop_front();
            }
            tail.push_back(line);
        }
        if sender.send(tail.into_iter().join("\n")).is_err() {
            tracing::debug!("Nobody is waiting for the output of the installer");
        }
    });
    receiver
}

/// The event the interface sees for a progress message of the installer.
///
/// The checks of the pre-flight phase are the only progress that carries an outcome the page
/// shows on its own rather than as part of the current phase, so they get an event of their own.
fn event_of(progress: PlaybookProgress) -> InstallEvent {
    match progress {
        PlaybookProgress::Check { id, passed, detail } => {
            InstallEvent::Check { id, passed, detail }
        }
        progress => InstallEvent::Progress(progress),
    }
}

/// pkexec exits with 126 or 127 when it did not run the program at all.
const fn failure_point(phase: Option<Phase>, exit_code: Option<i32>) -> FailurePoint {
    match (phase, exit_code) {
        // the pre-flight phase runs before the disk is opened, so a failure in it leaves the disk
        // as it was
        (Some(Phase::Preflight), _) => FailurePoint::Preflight,
        (Some(phase), _) => FailurePoint::During(phase),
        (None, Some(126 | 127)) => FailurePoint::NotStarted,
        (None, _) => FailurePoint::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cfg::ReadymadeConfig, state::ApplicationState};
    use libreadymade::disks::Disk;

    fn request(installation_type: InstallationType, copy_mode: CopyMode) -> InstallRequest {
        let mut config = ReadymadeConfig::default();
        config.install.copy_mode = copy_mode;
        config.install.bootc_imgref = Some("containers-storage:example".to_owned());
        InstallRequest {
            state: ApplicationState {
                destination_disk: Some(Disk {
                    disk_name: "Example".to_owned(),
                    os_name: None,
                    devpath: "/dev/does-not-exist".into(),
                    size: bytesize::ByteSize::b(0),
                }),
                installation_type: Some(installation_type),
                ..ApplicationState::default()
            },
            config,
            custom_mounts: None,
        }
    }

    #[test]
    fn whole_disk_bootc_plays_every_phase() {
        let playbook = to_playbook(&request(InstallationType::WholeDisk, CopyMode::Bootc)).unwrap();
        assert_eq!(
            playbook.phases(),
            [
                Phase::Preflight,
                Phase::Disk,
                Phase::Files,
                Phase::System,
                Phase::Cleanup
            ]
        );
        assert!(playbook.encryption.is_none());
    }

    #[test]
    fn incomplete_choices_are_refused() {
        let mut encrypted = request(InstallationType::WholeDisk, CopyMode::Bootc);
        encrypted.state.encrypt = true;
        assert!(to_playbook(&encrypted).is_err());

        let custom = request(InstallationType::Custom, CopyMode::Bootc);
        assert!(to_playbook(&custom).is_err());

        let dual = request(InstallationType::DualBoot(0), CopyMode::Bootc);
        assert!(to_playbook(&dual).is_err());
    }

    #[test]
    fn the_chosen_language_reaches_the_installed_system() {
        let language_of = |modules: &[Module]| {
            modules.iter().find_map(|module| match module {
                Module::Language(module) => Some(module.lang.clone()),
                _ => None,
            })
        };

        // an existing module is overwritten, everything else stays where it is
        let mut request = request(InstallationType::WholeDisk, CopyMode::Bootc);
        request.config.postinstall = vec![
            Module::Language(language::Language {
                lang: "en_US".to_owned(),
            }),
            Module::Fstab(libreadymade::backend::postinstall::fstab::Fstab),
        ];
        request.state.lang = Some("zh_CN".to_owned());
        let playbook = to_playbook(&request).unwrap();
        assert_eq!(language_of(&playbook.postinstall).as_deref(), Some("zh_CN"));
        assert_eq!(playbook.postinstall.len(), 2);
        assert!(matches!(playbook.postinstall[1], Module::Fstab(_)));

        // a configuration without the module gets one appended
        request.config.postinstall.clear();
        let playbook = to_playbook(&request).unwrap();
        assert_eq!(language_of(&playbook.postinstall).as_deref(), Some("zh_CN"));
        assert_eq!(playbook.postinstall.len(), 1);

        // without a selection nothing is added
        request.state.lang = None;
        assert!(to_playbook(&request).unwrap().postinstall.is_empty());
    }

    #[test]
    fn the_chosen_hostname_reaches_the_installed_system() {
        let hostname_of = |modules: &[Module]| {
            modules.iter().find_map(|module| match module {
                Module::Hostname(module) => Some(module.name.clone()),
                _ => None,
            })
        };

        // an existing module is overwritten, everything else stays where it is
        let mut request = request(InstallationType::WholeDisk, CopyMode::Bootc);
        request.config.postinstall = vec![
            Module::Hostname(libreadymade::backend::postinstall::hostname::Hostname {
                name: "old-name".to_owned(),
            }),
            Module::Fstab(libreadymade::backend::postinstall::fstab::Fstab),
        ];
        request.state.hostname = Some("my-kleinia".to_owned());
        let playbook = to_playbook(&request).unwrap();
        assert_eq!(
            hostname_of(&playbook.postinstall).as_deref(),
            Some("my-kleinia")
        );
        assert_eq!(playbook.postinstall.len(), 2);
        assert!(matches!(playbook.postinstall[1], Module::Fstab(_)));

        // a configuration without the module gets one appended
        request.config.postinstall.clear();
        let playbook = to_playbook(&request).unwrap();
        assert_eq!(
            hostname_of(&playbook.postinstall).as_deref(),
            Some("my-kleinia")
        );
        assert_eq!(playbook.postinstall.len(), 1);

        // an empty name means the default, so nothing is added
        request.state.hostname = None;
        assert!(to_playbook(&request).unwrap().postinstall.is_empty());
    }

    #[test]
    fn only_pkexec_refusing_counts_as_not_started() {
        assert_eq!(failure_point(None, Some(126)), FailurePoint::NotStarted);
        assert_eq!(failure_point(None, Some(127)), FailurePoint::NotStarted);
        assert_eq!(failure_point(None, Some(1)), FailurePoint::Unknown);
        assert_eq!(failure_point(None, None), FailurePoint::Unknown);
        assert_eq!(
            failure_point(Some(Phase::Files), Some(127)),
            FailurePoint::During(Phase::Files)
        );
    }

    #[test]
    fn a_failure_before_the_disk_is_opened_leaves_it_untouched() {
        // the pre-flight phase runs before anything is written, whatever the installer exited with
        assert_eq!(
            failure_point(Some(Phase::Preflight), Some(1)),
            FailurePoint::Preflight
        );
        assert_eq!(
            failure_point(Some(Phase::Preflight), None),
            FailurePoint::Preflight
        );
    }

    #[test]
    fn the_checks_of_the_preflight_reach_the_interface() {
        assert!(matches!(
            event_of(PlaybookProgress::Check {
                id: "tools".to_owned(),
                passed: false,
                detail: Some("the installer is missing umount".to_owned()),
            }),
            InstallEvent::Check {
                id,
                passed: false,
                detail: Some(detail),
            } if id == "tools" && detail == "the installer is missing umount"
        ));
        assert!(matches!(
            event_of(PlaybookProgress::Phase(Phase::Disk)),
            InstallEvent::Progress(PlaybookProgress::Phase(Phase::Disk))
        ));
    }

    #[test]
    fn only_the_end_of_the_output_is_kept() {
        let output = (0..500).map(|n| format!("line {n}\n")).join("");
        let kept = tee_stderr(std::io::Cursor::new(output)).recv().unwrap();
        assert_eq!(kept.lines().count(), REPORT_LINES);
        assert!(kept.ends_with("line 499"));
    }
}
