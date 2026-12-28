use crate::{
    brand::BrandView,
    prelude::*,
    step::Ticker,
    system::{self, InstallEvent, InstallFailure, InstallRequest},
};
use libreadymade::playbook::{Phase, PlaybookProgress};
use std::time::{Duration, Instant};

const PULSE_INTERVAL: Duration = Duration::from_millis(400);

pub struct InstallationPage {
    /// The phases that will run, in order. Empty until the playbook has been built.
    plan: Vec<Phase>,
    current: Option<Phase>,
    /// What the current phase is doing, if the backend says so.
    detail: Option<String>,
    started: Instant,
    phases: gtk::Box,
    progress: gtk::ProgressBar,
    /// Runs while the installation does.
    ticker: Option<Ticker>,
}

#[derive(Debug)]
pub enum InstallationPageMsg {
    Start(Box<InstallRequest>),
    Event(InstallEvent),
    Tick,
}

#[relm4::component(pub)]
impl Component for InstallationPage {
    type Init = ();
    type Input = InstallationPageMsg;
    type Output = AppMsg;
    type CommandOutput = Result<(), InstallFailure>;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Installation.tag()),
            #[watch]
            set_title: &t!("page-installation"),
            set_can_pop: false,

            #[name = "brand"]
            #[wrap(Some)]
            #[template]
            set_child = &BrandView {
                #[template_child]
                header {
                    // the window can't be closed now
                    set_show_start_title_buttons: false,
                    set_show_end_title_buttons: false,
                },
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-installation-title"),
                },
                #[template_child]
                body {
                    #[watch]
                    set_label: &t!("page-installation-desc"),
                },
                #[template_child]
                content {
                    #[local_ref]
                    phases -> gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_spacing: 9,
                        set_margin_bottom: 24,
                    },
                    adw::Clamp {
                        set_maximum_size: 460,
                        set_tightening_threshold: 460,
                        set_halign: gtk::Align::Start,

                        gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            set_spacing: 12,
                            set_width_request: 460,

                            #[local_ref]
                            progress -> gtk::ProgressBar {
                                set_pulse_step: 0.12,
                                #[watch]
                                update_property: &[gtk::accessible::Property::Label(&t!("page-installation-title"))],
                            },
                            gtk::Box {
                                set_spacing: 12,

                                gtk::Label {
                                    add_css_class: "brand-caption",
                                    set_hexpand: true,
                                    set_xalign: 0.0,
                                    set_ellipsize: gtk::pango::EllipsizeMode::End,
                                    #[watch]
                                    set_label: &model.caption(),
                                },
                                gtk::Label {
                                    add_css_class: "brand-caption",
                                    add_css_class: "numeric",
                                    #[watch]
                                    set_label: &t!(
                                        "page-installation-elapsed",
                                        time = format_elapsed(model.started.elapsed())
                                    ),
                                },
                            },
                        },
                    },
                },
            },
        }
    }

    fn init(
        (): Self::Init,
        root: Self::Root,
        _sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self {
            plan: vec![],
            current: None,
            detail: None,
            started: Instant::now(),
            phases: gtk::Box::default(),
            progress: gtk::ProgressBar::new(),
            ticker: None,
        };
        let (phases, progress) = (&model.phases, &model.progress);
        let widgets = view_output!();
        let mark = widgets.brand.mark.clone();
        root.connect_shown(move |_| mark.drift());
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            InstallationPageMsg::Start(request) => {
                self.plan = vec![];
                self.current = None;
                self.detail = None;
                self.started = Instant::now();
                self.show_phases();
                // without animations, the spinner alone shows that something is going on
                self.progress.set_visible(adw::is_animations_enabled(root));
                self.ticker = Some(Ticker::new(PULSE_INTERVAL, sender.input_sender(), || {
                    InstallationPageMsg::Tick
                }));
                let input = sender.input_sender().clone();
                sender.spawn_oneshot_command(move || {
                    system::install(&request, move |event| {
                        input.emit(InstallationPageMsg::Event(event));
                    })
                });
            }
            InstallationPageMsg::Tick => self.progress.pulse(),
            InstallationPageMsg::Event(InstallEvent::Plan(plan)) => {
                self.plan = plan;
                self.show_phases();
            }
            InstallationPageMsg::Event(InstallEvent::Progress(progress)) => match progress {
                PlaybookProgress::Phase(phase) => {
                    self.current = Some(phase);
                    self.detail = None;
                    self.show_phases();
                    root.announce(
                        &self.phase_name(phase),
                        gtk::AccessibleAnnouncementPriority::Medium,
                    );
                }
                PlaybookProgress::Stage(stage) | PlaybookProgress::StageProgress(stage) => {
                    self.detail = Some(translate_stage(stage));
                }
                PlaybookProgress::PostModule(module, index, total) => {
                    let index = index.saturating_add(1);
                    self.detail = Some(t!(
                        "page-installation-module",
                        module = translate_module(&module),
                        index = index,
                        total = total
                    ));
                }
            },
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        _: &Self::Root,
    ) {
        self.ticker = None;
        if let Err(failure) = &message {
            tracing::error!(?failure.point, "The installation failed: {}", failure.report);
        }
        sender.output(AppMsg::InstallationEnded(message)).unwrap();
    }
}

impl InstallationPage {
    fn caption(&self) -> String {
        self.detail.clone().unwrap_or_else(|| match self.current {
            None | Some(Phase::Disk | Phase::Files) => t!("page-installation-hint"),
            Some(Phase::System | Phase::Cleanup) => String::new(),
        })
    }

    fn phase_name(&self, phase: Phase) -> String {
        match phase {
            Phase::Disk if self.plan.contains(&Phase::Files) => t!("phase-disk"),
            Phase::Disk => t!("phase-disk-and-files"),
            Phase::Files => t!("phase-files"),
            Phase::System => t!("phase-system"),
            Phase::Cleanup => t!("phase-cleanup"),
        }
    }

    fn show_phases(&self) {
        while let Some(child) = self.phases.first_child() {
            self.phases.remove(&child);
        }
        let current =
            (self.current).and_then(|current| self.plan.iter().position(|&phase| phase == current));
        for (index, &phase) in self.plan.iter().enumerate() {
            let (class, state, indicator) = match current {
                Some(current) if index < current => (
                    "done",
                    t!("phase-state-done"),
                    gtk::Image::from_icon_name("object-select-symbolic").upcast::<gtk::Widget>(),
                ),
                Some(current) if index == current => (
                    "active",
                    t!("phase-state-active"),
                    adw::Spinner::builder()
                        .width_request(16)
                        .height_request(16)
                        .build()
                        .upcast(),
                ),
                _ => (
                    "waiting",
                    t!("phase-state-waiting"),
                    gtk::Image::builder()
                        .css_classes(["waiting"])
                        .pixel_size(11)
                        .valign(gtk::Align::Center)
                        .build()
                        .upcast(),
                ),
            };
            indicator.update_property(&[gtk::accessible::Property::Label(&state)]);
            let row = gtk::Box::builder()
                .css_classes(["phase", class])
                .spacing(12)
                .build();
            row.append(&indicator);
            row.append(&gtk::Label::new(Some(&self.phase_name(phase))));
            self.phases.append(&row);
        }
    }
}

/// The backend reports its stages in English. Stages without a translation are shown as they are.
fn translate_stage(stage: String) -> String {
    match stage.as_str() {
        "Extracting files" => t!("stage-extracting"),
        "Copying files" => t!("stage-copying"),
        "Regenerating initramfs" => t!("stage-initramfs"),
        "Generating system grub defaults" => t!("stage-grub"),
        "Generating stage 1 grub.cfg in ESP..." => t!("stage-grub1"),
        "Generating stage 2 grub.cfg in /boot/grub2/grub.cfg..." => t!("stage-grub2"),
        "Installing BIOS Grub2" => t!("stage-biosgrub"),
        "Reinstalling kernels" => t!("stage-kernel"),
        "Setting SELinux labels" => t!("stage-selinux"),
        _ => stage,
    }
}

/// The backend reports its post-install modules by identifier, the way they are named in the
/// configuration file. Modules without a translation are shown as they are.
fn translate_module(module: &str) -> String {
    match module {
        "CleanupBoot" => t!("page-installation-module-cleanup-boot"),
        "CryptSetup" => t!("page-installation-module-crypt-setup"),
        "Dracut" => t!("page-installation-module-dracut"),
        "EfiStub" => t!("page-installation-module-efi-stub"),
        "Fstab" => t!("page-installation-module-fstab"),
        "GRUB2" => t!("page-installation-module-grub2"),
        "InitialSetup" => t!("page-installation-module-initial-setup"),
        "Language" => t!("page-installation-module-language"),
        "PrepareFedora" => t!("page-installation-module-prepare-fedora"),
        "ReinstallKernel" => t!("page-installation-module-reinstall-kernel"),
        "Script" => t!("page-installation-module-script"),
        "SELinux" => t!("page-installation-module-selinux"),
        _ => module.to_owned(),
    }
}

fn format_elapsed(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_is_readable() {
        assert_eq!(format_elapsed(Duration::from_secs(5)), "0:05");
        assert_eq!(format_elapsed(Duration::from_secs(754)), "12:34");
        assert_eq!(format_elapsed(Duration::from_secs(3661)), "1:01:01");
    }
}
