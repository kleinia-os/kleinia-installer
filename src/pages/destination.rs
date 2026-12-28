use crate::{
    app::page_for,
    cfg::InstallationType,
    prelude::*,
    state::{disk_model, kernel_name},
    step::{Notice, StepView, Ticker, describe_problem, mountpoints, when_shown},
    system::{self, DiskProblem},
};
use gtk::glib;
use libreadymade::disks::Disk;
use std::{path::PathBuf, time::Duration};

/// How often to look for changes in what is mounted while the page is shown.
const CHECK_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Scan {
    Running,
    Done,
    Failed,
}

/// The widgets of one disk that change while the page is shown.
struct DiskRow {
    disk: Disk,
    problem: Option<DiskProblem>,
    row: adw::ActionRow,
    radio: gtk::CheckButton,
    notice: Notice,
}

pub struct DestinationPage {
    scan: Scan,
    disks: Vec<DiskRow>,
    list: gtk::ListBox,
    notices: gtk::Box,
    /// Runs while the page is shown.
    ticker: Option<Ticker>,
    checking: bool,
}

#[derive(Debug)]
pub enum DestinationPageMsg {
    Update,
    Shown(bool),
    Rescan,
    Check,
    /// The user picked the disk at this index.
    Select(usize),
    Unmount(usize),
    Next,
}

#[derive(Debug)]
pub enum DestinationPageCmd {
    Scanned(Result<Vec<Disk>>),
    Checked(Vec<(PathBuf, Option<DiskProblem>)>),
    Unmounted(String, Result<()>),
}

#[relm4::component(pub)]
impl Component for DestinationPage {
    type Init = ();
    type Input = DestinationPageMsg;
    type Output = AppMsg;
    type CommandOutput = DestinationPageCmd;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Destination.tag()),
            #[watch]
            set_title: &t!("page-destination"),
            connect_shown => DestinationPageMsg::Shown(true),
            connect_hidden => DestinationPageMsg::Shown(false),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                title {
                    #[watch]
                    set_visible: model.has_disks(),
                    #[watch]
                    set_label: &t!("page-destination-title"),
                },
                #[template_child]
                subtitle {
                    #[watch]
                    set_visible: model.has_disks(),
                    #[watch]
                    set_label: &if only_custom() {
                        t!("page-destination-subtitle-custom")
                    } else {
                        t!("page-destination-subtitle")
                    },
                },
                #[template_child]
                content {
                    adw::StatusPage {
                        #[watch]
                        set_visible: model.scan == Scan::Running,
                        set_paintable: Some(&spinner),
                        #[watch]
                        set_title: &t!("page-destination-scanning"),
                    },
                    adw::StatusPage {
                        #[watch]
                        set_visible: model.scan == Scan::Done && model.disks.is_empty(),
                        set_icon_name: Some("drive-harddisk-symbolic"),
                        #[watch]
                        set_title: &t!("page-destination-no-disk"),
                        #[watch]
                        set_description: Some(&t!("page-destination-no-disk-desc")),
                    },
                    adw::StatusPage {
                        #[watch]
                        set_visible: model.scan == Scan::Failed,
                        set_icon_name: Some("dialog-error-symbolic"),
                        #[watch]
                        set_title: &t!("page-destination-scan-failed"),
                    },

                    #[local_ref]
                    list -> gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,
                        #[watch]
                        set_visible: model.has_disks(),
                    },
                    #[local_ref]
                    notices -> gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_spacing: 12,
                        #[watch]
                        set_visible: model.disks.iter().any(|disk| disk.problem.is_some()),
                    },
                },
                #[template_child]
                actions {
                    #[name = "next"]
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        #[watch]
                        set_visible: model.has_disks(),
                        #[watch]
                        set_sensitive: APPLICATION_STATE.read().destination_disk.is_some(),
                        #[watch]
                        set_label: &t!("next"),
                        connect_clicked => DestinationPageMsg::Next,
                    },
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        #[watch]
                        set_visible: model.scan != Scan::Running && model.disks.is_empty(),
                        #[watch]
                        set_label: &t!("page-destination-rescan"),
                        connect_clicked => DestinationPageMsg::Rescan,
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
            scan: Scan::Running,
            disks: vec![],
            list: gtk::ListBox::new(),
            notices: gtk::Box::default(),
            ticker: None,
            checking: false,
        };
        let (list, notices) = (&model.list, &model.notices);
        let spinner = adw::SpinnerPaintable::new(None::<&gtk::Widget>);
        let widgets = view_output!();
        spinner.set_widget(Some(&root));
        when_shown(&root, Some(&widgets.next), &model.list);

        APPLICATION_STATE.subscribe(sender.input_sender(), |_| DestinationPageMsg::Update);
        // os-prober is slow, so start before the page is needed
        sender.input(DestinationPageMsg::Rescan);

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, _: &Self::Root) {
        match message {
            DestinationPageMsg::Update => self.translate(),
            DestinationPageMsg::Shown(shown) => {
                self.ticker = shown.then(|| {
                    Ticker::new(CHECK_INTERVAL, sender.input_sender(), || {
                        DestinationPageMsg::Check
                    })
                });
                sender.input(DestinationPageMsg::Check);
            }
            DestinationPageMsg::Rescan => {
                self.scan = Scan::Running;
                sender.spawn_oneshot_command(|| DestinationPageCmd::Scanned(system::scan_disks()));
            }
            DestinationPageMsg::Check => {
                if self.ticker.is_some() && !self.checking && !self.disks.is_empty() {
                    self.checking = true;
                    let disks = (self.disks.iter())
                        .map(|disk| disk.disk.devpath.clone())
                        .collect_vec();
                    sender.spawn_oneshot_command(move || {
                        DestinationPageCmd::Checked(check_disks(disks))
                    });
                }
            }
            DestinationPageMsg::Select(index) => {
                if let Some(disk) = self.disks.get(index).filter(|disk| disk.problem.is_none()) {
                    APPLICATION_STATE.write().destination_disk = Some(disk.disk.clone());
                }
            }
            DestinationPageMsg::Unmount(index) => {
                if let Some(DiskRow { disk, notice, .. }) = self.disks.get(index) {
                    notice.button.set_sensitive(false);
                    let disk = disk.clone();
                    sender.spawn_oneshot_command(move || {
                        DestinationPageCmd::Unmounted(
                            disk_model(&disk).to_owned(),
                            system::unmount(&disk.devpath),
                        )
                    });
                }
            }
            DestinationPageMsg::Next => sender.output(AppMsg::GoTo(next_page())).unwrap(),
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        _: &Self::Root,
    ) {
        match message {
            DestinationPageCmd::Scanned(Ok(mut disks)) => {
                self.scan = Scan::Done;
                disks.sort();
                self.show_disks(disks, &sender);
                sender.input(DestinationPageMsg::Check);
            }
            DestinationPageCmd::Scanned(Err(err)) => {
                tracing::error!(?err, "Cannot scan the disks");
                self.scan = Scan::Failed;
                self.show_disks(vec![], &sender);
            }
            DestinationPageCmd::Checked(problems) => {
                self.checking = false;
                for (devpath, problem) in problems {
                    if let Some(disk) = (self.disks.iter_mut())
                        .find(|disk| disk.disk.devpath == devpath)
                        .filter(|disk| disk.problem != problem)
                    {
                        disk.set_problem(problem);
                    }
                }
            }
            DestinationPageCmd::Unmounted(disk, result) => {
                for row in &self.disks {
                    row.notice.button.set_sensitive(true);
                }
                let toast = match result {
                    Ok(()) => t!("problem-unmounted", disk = disk),
                    Err(err) => {
                        tracing::error!(?err, "Cannot unmount the disk");
                        format!("{}: {err}", t!("problem-unmount-failed", disk = disk))
                    }
                };
                sender.output(AppMsg::Toast(toast)).unwrap();
                sender.input(DestinationPageMsg::Check);
            }
        }
    }
}

impl DestinationPage {
    fn has_disks(&self) -> bool {
        self.scan == Scan::Done && !self.disks.is_empty()
    }

    /// Replace the list. Nothing is selected afterwards.
    fn show_disks(&mut self, disks: Vec<Disk>, sender: &ComponentSender<Self>) {
        self.list.remove_all();
        for disk in self.disks.drain(..) {
            self.notices.remove(&*disk.notice);
        }
        APPLICATION_STATE.write().destination_disk = None;

        let group = gtk::CheckButton::new();
        self.disks = disks
            .into_iter()
            .enumerate()
            .map(|(index, disk)| {
                let row = DiskRow::new(disk, index, &group, sender);
                self.list.append(&row.row);
                self.notices.append(&*row.notice);
                row
            })
            .collect();
        self.translate();
    }

    fn translate(&self) {
        for disk in &self.disks {
            disk.translate();
        }
    }
}

impl DiskRow {
    fn new(
        disk: Disk,
        index: usize,
        group: &gtk::CheckButton,
        sender: &ComponentSender<DestinationPage>,
    ) -> Self {
        let radio = gtk::CheckButton::builder()
            .group(group)
            .valign(gtk::Align::Center)
            .build();
        let input = sender.input_sender().clone();
        radio.connect_toggled(move |radio| {
            if radio.is_active() {
                input.emit(DestinationPageMsg::Select(index));
            }
        });

        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(disk_model(&disk)))
            .activatable_widget(&radio)
            .build();
        row.add_prefix(
            &gtk::Image::builder()
                .icon_name("drive-harddisk-symbolic")
                .icon_size(gtk::IconSize::Large)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        row.add_suffix(&gtk::Label::new(Some(&glib::format_size(
            disk.size.as_u64(),
        ))));
        row.add_suffix(&radio);

        let notice = Notice::init(());
        notice.set_visible(false);
        let input = sender.input_sender().clone();
        notice
            .button
            .connect_clicked(move |_| input.emit(DestinationPageMsg::Unmount(index)));

        Self {
            disk,
            problem: None,
            row,
            radio,
            notice,
        }
    }

    fn set_problem(&mut self, problem: Option<DiskProblem>) {
        self.row.set_sensitive(problem.is_none());
        self.notice.set_visible(problem.is_some());
        let was_selected = (APPLICATION_STATE.read().destination_disk.as_ref())
            .is_some_and(|selected| selected.devpath == self.disk.devpath);
        if problem.is_some() && was_selected {
            self.radio.set_active(false);
            APPLICATION_STATE.write().destination_disk = None;
        }
        self.problem = problem;
        self.translate();
    }

    fn translate(&self) {
        let status = match &self.problem {
            Some(DiskProblem::Mounted(mounts)) => {
                t!("disk-mounted-at", mountpoint = mountpoints(mounts))
            }
            Some(DiskProblem::OpenBy(_)) => t!("disk-open"),
            Some(DiskProblem::CheckFailed(_)) | None => self
                .disk
                .os_name
                .clone()
                .map_or_else(|| t!("disk-no-os"), |os| t!("disk-has-os", os = os)),
        };
        self.row.set_subtitle(&format!(
            "{} · <tt>{}</tt>",
            glib::markup_escape_text(&status),
            glib::markup_escape_text(&kernel_name(&self.disk)),
        ));
        if let Some(problem) = &self.problem {
            let (title, body, can_unmount) = describe_problem(disk_model(&self.disk), problem);
            // the row already says where it is mounted
            let body = if can_unmount {
                t!("problem-mounted")
            } else {
                body
            };
            let notice = &self.notice;
            notice.title.set_label(&title);
            notice.body.set_label(&body);
            notice.button.set_label(&t!("problem-unmount"));
            notice.button.set_visible(can_unmount);
        }
    }
}

fn check_disks(disks: Vec<PathBuf>) -> Vec<(PathBuf, Option<DiskProblem>)> {
    disks
        .into_iter()
        .map(|disk| {
            let problem = system::disk_problem(&disk);
            (disk, problem)
        })
        .collect()
}

fn only_custom() -> bool {
    CONFIG.read().install.allowed_installtypes == [InstallationType::Custom]
}

/// Go straight to the details if there is only one way to install.
fn next_page() -> Page {
    if let [installation_type] = CONFIG.read().install.allowed_installtypes[..]
        && !matches!(installation_type, InstallationType::DualBoot(_))
    {
        APPLICATION_STATE.write().installation_type = Some(installation_type);
        page_for(installation_type)
    } else {
        Page::InstallationType
    }
}
