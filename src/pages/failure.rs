use crate::{
    cfg::InstallationType,
    prelude::*,
    step::{StepView, when_shown},
    system::{FailurePoint, InstallFailure},
};
use gtk::glib;
use libreadymade::playbook::Phase;
use std::path::PathBuf;

pub struct FailurePage {
    point: FailurePoint,
    log: gtk::TextBuffer,
}

#[derive(Debug)]
pub enum FailurePageMsg {
    Show(InstallFailure),
    SaveLog,
}

#[relm4::component(pub)]
impl Component for FailurePage {
    type Init = ();
    type Input = FailurePageMsg;
    type Output = AppMsg;
    type CommandOutput = std::io::Result<PathBuf>;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Failure.tag()),
            #[watch]
            set_title: &t!("page-failure"),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                icon {
                    set_visible: true,
                    set_icon_name: Some("dialog-error-symbolic"),
                },
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-failure-title"),
                },
                #[template_child]
                subtitle {
                    #[watch]
                    set_label: &model.description(),
                },
                #[template_child]
                content {
                    gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,

                        adw::ExpanderRow {
                            #[watch]
                            set_title: &t!("page-failure-details"),

                            add_row = &gtk::ListBoxRow {
                                set_activatable: false,
                                set_focusable: false,

                                gtk::ScrolledWindow {
                                    set_max_content_height: 180,
                                    set_propagate_natural_height: true,

                                    gtk::TextView {
                                        add_css_class: "log",
                                        set_buffer: Some(&model.log),
                                        set_editable: false,
                                        set_monospace: true,
                                        set_wrap_mode: gtk::WrapMode::WordChar,
                                        // keep Tab for moving on
                                        set_accepts_tab: false,
                                    },
                                },
                            },
                        },
                    },
                },
                #[template_child]
                actions {
                    gtk::Button {
                        add_css_class: "pill",
                        #[watch]
                        set_label: &t!("page-failure-save-log"),
                        connect_clicked => FailurePageMsg::SaveLog,
                    },
                    #[name = "retry"]
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        #[watch]
                        set_label: &t!("page-failure-retry"),
                        connect_clicked[sender] => move |_| {
                            sender.output(AppMsg::Retry).unwrap();
                        },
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
            point: FailurePoint::Unknown,
            log: gtk::TextBuffer::default(),
        };
        let widgets = view_output!();
        when_shown(&root, None, &widgets.retry);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, _: &Self::Root) {
        match message {
            FailurePageMsg::Show(failure) => {
                self.point = failure.point;
                self.log
                    .set_text(&strip_ansi_escapes::strip_str(&failure.report));
            }
            FailurePageMsg::SaveLog => {
                let (start, end) = self.log.bounds();
                let report = self.log.text(&start, &end, true).to_string();
                let folder = glib::user_special_dir(glib::UserDirectory::Downloads)
                    .unwrap_or_else(glib::home_dir);
                sender.spawn_oneshot_command(move || save_log(folder, &report));
            }
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        _: &Self::Root,
    ) {
        let toast = match message {
            Ok(path) => t!("page-failure-log-saved", path = path.display().to_string()),
            Err(err) => format!("{}: {err}", t!("page-failure-log-failed")),
        };
        sender.output(AppMsg::Toast(toast)).unwrap();
    }
}

impl FailurePage {
    fn description(&self) -> String {
        let custom = APPLICATION_STATE.read().installation_type == Some(InstallationType::Custom);
        match self.point {
            FailurePoint::NotStarted => t!("page-failure-not-started"),
            _ if custom => t!("page-failure-custom"),
            FailurePoint::Unknown => t!("page-failure-unknown"),
            FailurePoint::During(Phase::Disk) => t!("page-failure-disk"),
            FailurePoint::During(Phase::Files) => t!("page-failure-files"),
            FailurePoint::During(Phase::System | Phase::Cleanup) => t!("page-failure-system"),
        }
    }
}

/// Write the failure report, followed by the log of the installer itself.
fn save_log(folder: PathBuf, report: &str) -> std::io::Result<PathBuf> {
    let own_log = match crate::LOG_FILE.get() {
        Some(path) => std::fs::read_to_string(path)
            .unwrap_or_else(|err| format!("{} cannot be read: {err}", path.display())),
        None => String::new(),
    };
    let time = glib::DateTime::now_local()
        .and_then(|now| now.format("%Y%m%d-%H%M%S"))
        .map_err(std::io::Error::other)?;
    let path = folder.join(format!("installer-{time}.log"));
    std::fs::create_dir_all(&folder)?;
    std::fs::write(&path, format!("{report}\n\n{own_log}"))?;
    Ok(path)
}
