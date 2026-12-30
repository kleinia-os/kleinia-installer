use crate::{
    cfg::InstallationType,
    pages::installationtype::installation_type_name,
    prelude::*,
    step::{Notice, StepView, Ticker, describe_problem, value_row, when_shown},
    system::{self, DiskProblem},
};
use gtk::glib;
use libreadymade::disks::Disk;
use std::time::Duration;

/// How often to check that the disk is still free while the page is shown.
const CHECK_INTERVAL: Duration = Duration::from_secs(1);

pub struct ConfirmationPage {
    summary: gtk::ListBox,
    /// `None` until the first check has finished. The installation can't start before that.
    check: Option<Option<DiskProblem>>,
    checking: bool,
    /// The last checks before starting are running, or their question is open.
    starting: bool,
    /// Runs while the page is shown.
    ticker: Option<Ticker>,
}

#[derive(Debug)]
pub enum ConfirmationPageMsg {
    Update,
    Shown(bool),
    Check,
    Unmount,
    Start,
    /// The answer to the question about the EFI partition.
    EraseEfi(bool),
}

#[derive(Debug)]
pub enum ConfirmationPageCmd {
    Checked(Option<DiskProblem>),
    Unmounted(String, Result<()>),
    /// The disk was checked once more, and searched for an EFI partition that would be erased.
    ReadyToStart(Result<bool, DiskProblem>),
}

#[relm4::component(pub)]
impl Component for ConfirmationPage {
    type Init = ();
    type Input = ConfirmationPageMsg;
    type Output = AppMsg;
    type CommandOutput = ConfirmationPageCmd;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Confirmation.tag()),
            #[watch]
            set_title: &t!("page-confirmation"),
            connect_shown => ConfirmationPageMsg::Shown(true),
            connect_hidden => ConfirmationPageMsg::Shown(false),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                title {
                    #[watch]
                    set_label: &if is_custom() {
                        t!("page-confirmation-title-custom")
                    } else {
                        t!("page-confirmation-title", disk = APPLICATION_STATE.read().disk_model())
                    },
                },
                #[template_child]
                subtitle {
                    set_visible: false,
                },
                #[template_child]
                content {
                    #[template]
                    Notice {
                        #[watch]
                        set_visible: model.problem().is_some(),
                        #[template_child]
                        title {
                            #[watch]
                            set_label: &model.problem_text().0,
                        },
                        #[template_child]
                        body {
                            #[watch]
                            set_label: &model.problem_text().1,
                        },
                        #[template_child]
                        button {
                            #[watch]
                            set_visible: model.problem_text().2,
                            #[watch]
                            set_label: &t!("problem-unmount"),
                            connect_clicked => ConfirmationPageMsg::Unmount,
                        },
                    },
                    #[template]
                    Notice {
                        #[watch]
                        set_visible: erased_os().is_some(),
                        #[template_child]
                        title {
                            #[watch]
                            set_label: &t!("page-confirmation-os-title", os = erased_os().unwrap_or_default()),
                        },
                        #[template_child]
                        body {
                            #[watch]
                            set_label: &t!("page-confirmation-os-body"),
                        },
                    },
                    #[local_ref]
                    summary -> gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,
                    },
                    gtk::Label {
                        add_css_class: "dimmed",
                        set_justify: gtk::Justification::Center,
                        set_wrap: true,
                        #[watch]
                        set_visible: erased_os().is_none(),
                        #[watch]
                        set_label: &if is_custom() {
                            t!("page-confirmation-custom-note")
                        } else {
                            t!("page-confirmation-erase-note")
                        },
                    },
                },
                #[template_child]
                actions {
                    #[name = "start"]
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "destructive-action",
                        #[watch]
                        set_sensitive: model.check == Some(None) && !model.starting,
                        #[watch]
                        set_label: &if is_custom() {
                            t!("page-confirmation-install")
                        } else {
                            t!("page-confirmation-erase")
                        },
                        connect_clicked => ConfirmationPageMsg::Start,
                    },
                },
            },
        }
    }

    fn init(
        (): Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            summary: gtk::ListBox::new(),
            check: None,
            checking: false,
            starting: false,
            ticker: None,
        };
        let summary = &model.summary;
        let widgets = view_output!();
        // Enter must not erase a disk, so there is no default button
        when_shown(&root, None, &root);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| ConfirmationPageMsg::Update);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            ConfirmationPageMsg::Update => self.summarise(),
            ConfirmationPageMsg::Shown(true) => {
                self.check = None;
                self.starting = false;
                self.ticker = Some(Ticker::new(CHECK_INTERVAL, sender.input_sender(), || {
                    ConfirmationPageMsg::Check
                }));
                sender.input(ConfirmationPageMsg::Check);
            }
            ConfirmationPageMsg::Shown(false) => self.ticker = None,
            ConfirmationPageMsg::Check => {
                if let Some(disk) = destination().filter(|_| !self.checking) {
                    self.checking = true;
                    sender.spawn_oneshot_command(move || {
                        ConfirmationPageCmd::Checked(system::disk_problem(&disk.devpath))
                    });
                }
            }
            ConfirmationPageMsg::Unmount => {
                if let Some(disk) = destination() {
                    let model = APPLICATION_STATE.read().disk_model();
                    sender.spawn_oneshot_command(move || {
                        ConfirmationPageCmd::Unmounted(model, system::unmount(&disk.devpath))
                    });
                }
            }
            ConfirmationPageMsg::Start => {
                if let Some(disk) = destination().filter(|_| !self.starting) {
                    self.starting = true;
                    let whole_disk = APPLICATION_STATE.read().installation_type
                        == Some(InstallationType::WholeDisk);
                    sender.spawn_oneshot_command(move || {
                        ConfirmationPageCmd::ReadyToStart(last_checks(&disk, whole_disk))
                    });
                }
            }
            ConfirmationPageMsg::EraseEfi(true) => {
                sender.output(AppMsg::StartInstallation).unwrap();
            }
            ConfirmationPageMsg::EraseEfi(false) => {
                self.starting = false;
                root.grab_focus();
            }
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        match message {
            ConfirmationPageCmd::Checked(problem) => {
                self.checking = false;
                self.check = Some(problem);
            }
            ConfirmationPageCmd::Unmounted(disk, result) => {
                let toast = match result {
                    Ok(()) => t!("problem-unmounted", disk = disk),
                    Err(err) => {
                        tracing::error!(?err, "Cannot unmount the disk");
                        format!("{}: {err}", t!("problem-unmount-failed", disk = disk))
                    }
                };
                sender.output(AppMsg::Toast(toast)).unwrap();
                sender.input(ConfirmationPageMsg::Check);
            }
            ConfirmationPageCmd::ReadyToStart(Ok(true)) => ask_about_efi(root, &sender),
            ConfirmationPageCmd::ReadyToStart(Ok(false)) => {
                sender.output(AppMsg::StartInstallation).unwrap();
            }
            ConfirmationPageCmd::ReadyToStart(Err(problem)) => {
                self.starting = false;
                self.check = Some(Some(problem));
            }
        }
    }
}

impl ConfirmationPage {
    fn problem(&self) -> Option<&DiskProblem> {
        self.check.as_ref().and_then(Option::as_ref)
    }

    fn problem_text(&self) -> (String, String, bool) {
        self.problem()
            .map(|problem| describe_problem(&APPLICATION_STATE.read().disk_model(), problem))
            .unwrap_or_default()
    }

    fn summarise(&self) {
        self.summary.remove_all();
        let state = APPLICATION_STATE.read();
        let (Some(disk), Some(installation_type)) =
            (&state.destination_disk, state.installation_type)
        else {
            return;
        };
        let size = glib::format_size(disk.size.as_u64());
        let mut rows = vec![
            (
                t!("page-confirmation-system"),
                CONFIG.read().distro.name.clone(),
            ),
            (
                t!("page-confirmation-disk"),
                format!("{} · {size}", state.disk_model()),
            ),
            (
                t!("page-confirmation-type"),
                installation_type_name(installation_type),
            ),
            (
                t!("page-confirmation-hostname"),
                state
                    .hostname
                    .clone()
                    .unwrap_or_else(|| t!("page-confirmation-hostname-default")),
            ),
        ];
        if installation_type != InstallationType::Custom {
            rows.push((
                t!("page-confirmation-encryption"),
                match (state.encrypt, state.tpm) {
                    (false, _) => t!("page-confirmation-encryption-off"),
                    (true, true) => t!("page-confirmation-encryption-tpm"),
                    (true, false) => t!("page-confirmation-encryption-password"),
                },
            ));
        }
        for (title, value) in rows {
            self.summary.append(&value_row(&title, &value));
        }
    }
}

fn destination() -> Option<Disk> {
    APPLICATION_STATE.read().destination_disk.clone()
}

fn is_custom() -> bool {
    APPLICATION_STATE.read().installation_type == Some(InstallationType::Custom)
}

/// The system that is lost by installing.
fn erased_os() -> Option<String> {
    destination()
        .filter(|_| !is_custom())
        .and_then(|disk| disk.os_name)
}

fn last_checks(disk: &Disk, whole_disk: bool) -> Result<bool, DiskProblem> {
    if let Some(problem) = system::disk_problem(&disk.devpath) {
        return Err(problem);
    }
    if !whole_disk {
        return Ok(false);
    }
    system::has_efi_partition(&disk.devpath)
        .map_err(|err| DiskProblem::CheckFailed(format!("{err:#}")))
}

/// A whole-disk installation recreates every partition of the target disk, so its EFI partition is
/// erased together with whatever boot loader it holds; the user is asked to confirm that.
fn ask_about_efi(page: &adw::NavigationPage, sender: &ComponentSender<ConfirmationPage>) {
    let dialog = adw::AlertDialog::new(
        Some(&t!("dialog-confirm-warn-efipartfound-title")),
        Some(&t!(
            "dialog-confirm-warn-efipartfound-desc",
            disk = APPLICATION_STATE.read().disk_model()
        )),
    );
    dialog.add_responses(&[
        ("back", &t!("dialog-confirm-warn-efipartfound-cancel")),
        ("erase", &t!("dialog-confirm-warn-efipartfound-confirm")),
    ]);
    dialog.set_response_appearance("erase", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("back"));
    dialog.set_close_response("back");
    let sender = sender.clone();
    dialog.connect_response(None, move |_, response| {
        sender.input(ConfirmationPageMsg::EraseEfi(response == "erase"));
    });
    dialog.present(Some(page));
}
