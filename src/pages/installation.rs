use crate::{
    brand::BrandView,
    prelude::*,
    step::Ticker,
    system::{self, InstallEvent, InstallFailure, InstallRequest},
};
use libreadymade::playbook::{Phase, PlaybookProgress};
use std::time::{Duration, Instant};

const PULSE_INTERVAL: Duration = Duration::from_millis(400);

/// How short the list of steps may get before it scrolls; below this the page is too small to
/// show anything useful.
const MIN_STEPS_HEIGHT: i32 = 96;

/// The checks the pre-flight phase runs, in the order the backend reports them.
///
/// The backend names each check in the outcome it reports; listing the names here as well lets
/// the interface show the ones that are still to come. A check the interface does not know about
/// is added to the list when the backend reports it, under the name the backend gave it.
const PREFLIGHT_CHECKS: [&str; 8] = [
    "tools",
    "image",
    "image-layout",
    "definitions",
    "encryption",
    "disk",
    "space",
    "environment",
];

/// One check of the pre-flight phase.
struct Check {
    /// The name of the check, as the backend reports it.
    id: String,
    /// The outcome the backend reported, or `None` while it has not run the check yet.
    passed: Option<bool>,
    /// What the check found. The backend writes it in English, so it is shown as it is.
    detail: Option<String>,
}

/// The checks of the pre-flight phase, in the order the interface lists them.
#[derive(Default)]
struct Checks(Vec<Check>);

impl Checks {
    /// The checks the backend is expected to report, none of which has run yet.
    fn planned() -> Self {
        Self(
            PREFLIGHT_CHECKS
                .iter()
                .map(|&id| Check {
                    id: id.to_owned(),
                    passed: None,
                    detail: None,
                })
                .collect(),
        )
    }

    /// Record the outcome of the check `id`, adding it to the list when the backend reports a check
    /// the interface did not expect.
    fn report(&mut self, id: String, passed: bool, detail: Option<String>) {
        match self.0.iter_mut().find(|check| check.id == id) {
            Some(check) => {
                check.passed = Some(passed);
                check.detail = detail;
            }
            None => self.0.push(Check {
                id,
                passed: Some(passed),
                detail,
            }),
        }
    }

    fn all(&self) -> &[Check] {
        &self.0
    }
}

pub struct InstallationPage {
    /// The phases that will run, in order. Empty until the playbook has been built.
    plan: Vec<Phase>,
    /// The checks of the pre-flight phase and what each of them found so far.
    checks: Checks,
    current: Option<Phase>,
    /// What the current phase is doing, if the backend says so.
    detail: Option<String>,
    started: Instant,
    phases: gtk::Box,
    /// Scrolls the list of steps when the page is too short to show it whole.
    steps: gtk::ScrolledWindow,
    /// The page of the brand backdrop that holds the steps and the status line.
    content: gtk::Box,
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
                            // the hint and the timer are above the list of steps, not below it:
                            // a language whose rows are taller must not push them off the page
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
                    #[local_ref]
                    steps -> gtk::ScrolledWindow {
                        set_hscrollbar_policy: gtk::PolicyType::Never,
                        set_vscrollbar_policy: gtk::PolicyType::Automatic,
                        set_propagate_natural_height: true,
                        set_margin_top: 18,
                        set_margin_bottom: 24,

                        #[local_ref]
                        phases -> gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            set_spacing: 9,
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
        let mut model = Self {
            plan: vec![],
            checks: Checks::default(),
            current: None,
            detail: None,
            started: Instant::now(),
            phases: gtk::Box::new(gtk::Orientation::Vertical, 9),
            steps: gtk::ScrolledWindow::new(),
            content: gtk::Box::new(gtk::Orientation::Vertical, 0),
            progress: gtk::ProgressBar::new(),
            ticker: None,
        };
        let (phases, steps, progress) = (&model.phases, &model.steps, &model.progress);
        let widgets = view_output!();
        model.content = widgets.brand.content.clone();
        let mark = widgets.brand.mark.clone();
        root.connect_shown(move |_| mark.drift());
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            InstallationPageMsg::Start(request) => {
                self.plan = vec![];
                self.checks = Checks::planned();
                self.current = None;
                self.detail = None;
                self.started = Instant::now();
                self.show_phases(root);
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
            InstallationPageMsg::Tick => {
                self.progress.pulse();
                // the window may have been resized while the installation runs
                self.fit_steps(root);
            }
            InstallationPageMsg::Event(InstallEvent::Plan(plan)) => {
                self.plan = plan;
                self.show_phases(root);
            }
            InstallationPageMsg::Event(InstallEvent::Check { id, passed, detail }) => {
                self.show_check(root, id, passed, detail);
            }
            InstallationPageMsg::Event(InstallEvent::Progress(progress)) => match progress {
                PlaybookProgress::Phase(phase) => {
                    self.current = Some(phase);
                    self.detail = None;
                    self.show_phases(root);
                    root.announce(
                        &self.phase_name(phase),
                        gtk::AccessibleAnnouncementPriority::Medium,
                    );
                }
                PlaybookProgress::Stage(stage) | PlaybookProgress::StageProgress(stage) => {
                    self.detail = Some(translate_stage(stage));
                }
                // `install` reports the checks as `InstallEvent::Check`; one that arrives with
                // the rest of the progress says the same thing and is shown the same way
                PlaybookProgress::Check { id, passed, detail } => {
                    self.show_check(root, id, passed, detail);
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
        hint(self.current, self.detail.as_deref())
    }

    fn phase_name(&self, phase: Phase) -> String {
        match phase {
            Phase::Preflight => t!("phase-preflight"),
            Phase::Disk if self.plan.contains(&Phase::Files) => t!("phase-disk"),
            Phase::Disk => t!("phase-disk-and-files"),
            Phase::Files => t!("phase-files"),
            Phase::System => t!("phase-system"),
            Phase::Cleanup => t!("phase-cleanup"),
        }
    }

    /// Show the outcome of one check of the pre-flight phase.
    fn show_check(
        &mut self,
        root: &adw::NavigationPage,
        id: String,
        passed: bool,
        detail: Option<String>,
    ) {
        self.checks.report(id, passed, detail);
        self.show_phases(root);
    }

    fn show_phases(&self, root: &adw::NavigationPage) {
        while let Some(child) = self.phases.first_child() {
            self.phases.remove(&child);
        }
        let current =
            (self.current).and_then(|current| self.plan.iter().position(|&phase| phase == current));
        for (index, (phase, checks)) in listed_steps(&self.plan, &self.checks, self.current)
            .into_iter()
            .enumerate()
        {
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
            // the checks are only of interest while they run: they are listed under the step that
            // is doing them, and the next phase redraws the steps without them
            if let Some(checks) = checks {
                self.show_checks(checks);
            }
        }
        self.fit_steps(root);
    }

    /// Keep the list of steps inside the page.
    ///
    /// The hint and the timer sit above the list and must stay visible, while the rows of a
    /// language can be taller than the space that is left; the list therefore takes that space
    /// and scrolls beyond it.
    fn fit_steps(&self, root: &adw::NavigationPage) {
        let available = root.height();
        if available <= 0 {
            return;
        }
        let width = self.content.width();
        let width = if width > 0 { width } else { -1 };
        let content = self.content.measure(gtk::Orientation::Vertical, width).1;
        let fixed = content - self.steps.measure(gtk::Orientation::Vertical, width).1;
        let height = max_steps_height(available, fixed);
        if self.steps.max_content_height() != height {
            self.steps.set_max_content_height(height);
        }
    }

    /// List the checks of the pre-flight phase under its step, each with what it found.
    fn show_checks(&self, checks: &[Check]) {
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(28)
            .build();
        for check in checks {
            let state = match check.passed {
                None => t!("check-pending"),
                Some(true) => t!("check-passed"),
                Some(false) => t!("check-failed"),
            };
            let indicator = match check.passed {
                None => gtk::Image::builder()
                    .css_classes(["waiting"])
                    .pixel_size(11)
                    .valign(gtk::Align::Center)
                    .build()
                    .upcast::<gtk::Widget>(),
                Some(true) => gtk::Image::from_icon_name("object-select-symbolic").upcast(),
                Some(false) => gtk::Image::from_icon_name("dialog-error-symbolic").upcast(),
            };
            indicator.update_property(&[gtk::accessible::Property::Label(&state)]);
            let row = gtk::Box::builder()
                .css_classes(["phase"])
                .spacing(12)
                .build();
            match check.passed {
                None => {}
                Some(true) => row.add_css_class("done"),
                // the check that stopped the installation is what the user is looking for
                Some(false) => row.add_css_class("active"),
            }
            let text = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .build();
            text.append(
                &gtk::Label::builder()
                    .label(check_title(&check.id))
                    .xalign(0.0)
                    .build(),
            );
            // what a check that passed found is of no use to the user, and a check that has not run
            // has nothing to say yet
            if check.passed == Some(false)
                && let Some(detail) = &check.detail
            {
                text.append(
                    &gtk::Label::builder()
                        .css_classes(["caption", "monospace", "dim-label"])
                        .label(detail)
                        .xalign(0.0)
                        .wrap(true)
                        .max_width_chars(64)
                        .build(),
                );
            }
            row.append(&indicator);
            row.append(&text);
            list.append(&row);
        }
        self.phases.append(&list);
    }
}

/// The line under the progress bar: what the installation is doing, or the hint about the phase it
/// is in. It is shown above the list of steps, so it stays visible whatever the list does.
fn hint(current: Option<Phase>, detail: Option<&str>) -> String {
    detail
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| match current {
            None | Some(Phase::Disk | Phase::Files) => t!("page-installation-hint"),
            Some(Phase::Preflight) => t!("page-installation-hint-preflight"),
            Some(Phase::System | Phase::Cleanup) => String::new(),
        })
}

/// The steps the page lists, in order, each with the checks that run under it.
///
/// The checks are listed under the pre-flight step while it runs; every other step has none.
fn listed_steps<'a>(
    plan: &'a [Phase],
    checks: &'a Checks,
    current: Option<Phase>,
) -> Vec<(Phase, Option<&'a [Check]>)> {
    plan.iter()
        .map(|&phase| {
            let listed =
                (Some(phase) == current && phase == Phase::Preflight).then(|| checks.all());
            (phase, listed)
        })
        .collect()
}

/// How tall the list of steps may be on a page of `available` height whose other content takes
/// `fixed` height. The list scrolls when the rows of a language need more than that.
fn max_steps_height(available: i32, fixed: i32) -> i32 {
    (available - fixed).max(MIN_STEPS_HEIGHT)
}

/// The title of one check of the pre-flight phase. A check without a translation is shown under the
/// name the backend gave it.
fn check_title(id: &str) -> String {
    match id {
        "tools" => t!("check-tools"),
        "image" => t!("check-image"),
        "image-layout" => t!("check-image-layout"),
        "definitions" => t!("check-definitions"),
        "encryption" => t!("check-encryption"),
        "disk" => t!("check-disk"),
        "space" => t!("check-space"),
        "environment" => t!("check-environment"),
        _ => id.to_owned(),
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
        "Hostname" => t!("page-installation-module-hostname"),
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

    fn found<'a>(checks: &'a Checks, id: &str) -> &'a Check {
        checks
            .all()
            .iter()
            .find(|check| check.id == id)
            .expect("the check is part of the list")
    }

    #[test]
    fn a_check_keeps_the_outcome_that_was_reported_for_it() {
        let mut checks = Checks::planned();
        assert_eq!(checks.all().len(), PREFLIGHT_CHECKS.len());
        assert!(checks.all().iter().all(|check| check.passed.is_none()));

        checks.report(
            "image".to_owned(),
            false,
            Some("the copy source /mnt/live-base does not exist".to_owned()),
        );
        assert_eq!(found(&checks, "image").passed, Some(false));
        assert_eq!(
            found(&checks, "image").detail.as_deref(),
            Some("the copy source /mnt/live-base does not exist")
        );

        // reporting the same check again replaces its outcome rather than adding a row
        checks.report("image".to_owned(), true, None);
        assert_eq!(checks.all().len(), PREFLIGHT_CHECKS.len());
        assert_eq!(found(&checks, "image").passed, Some(true));
        assert_eq!(found(&checks, "image").detail, None);
    }

    #[test]
    fn a_check_the_interface_does_not_know_is_listed_after_the_known_ones() {
        let mut checks = Checks::planned();
        checks.report("future-check".to_owned(), true, None);
        assert_eq!(checks.all().len(), PREFLIGHT_CHECKS.len() + 1);
        let last = checks.all().last().unwrap();
        assert_eq!(last.id, "future-check");
        assert_eq!(last.passed, Some(true));
    }

    #[test]
    fn elapsed_time_is_readable() {
        assert_eq!(format_elapsed(Duration::from_secs(5)), "0:05");
        assert_eq!(format_elapsed(Duration::from_secs(754)), "12:34");
        assert_eq!(format_elapsed(Duration::from_secs(3661)), "1:01:01");
    }

    #[test]
    fn the_steps_and_the_hint_are_shown_together() {
        let plan = [
            Phase::Preflight,
            Phase::Disk,
            Phase::Files,
            Phase::System,
            Phase::Cleanup,
        ];
        let mut checks = Checks::planned();
        checks.report("tools".to_owned(), true, None);
        let steps = listed_steps(&plan, &checks, Some(Phase::Preflight));

        assert_eq!(steps.len(), plan.len());
        assert_eq!(steps[0].0, Phase::Preflight);
        assert_eq!(
            steps[0]
                .1
                .expect("the running pre-flight lists its checks")
                .len(),
            PREFLIGHT_CHECKS.len()
        );
        assert!(steps[1..].iter().all(|(_, checks)| checks.is_none()));

        // the hint is on screen while those steps are
        assert_eq!(
            hint(Some(Phase::Preflight), None),
            t!("page-installation-hint-preflight")
        );
        assert!(!hint(Some(Phase::Preflight), None).is_empty());

        // the hint gives way to what a step is doing, and a finishing phase has nothing to say
        assert_eq!(
            hint(Some(Phase::Disk), Some("Copying files")),
            "Copying files"
        );
        assert_eq!(hint(Some(Phase::System), None), "");

        // before any phase runs, no step carries checks
        assert!(
            listed_steps(&plan, &checks, None)
                .iter()
                .all(|(_, c)| c.is_none())
        );
    }

    #[test]
    fn the_list_of_steps_takes_the_space_the_page_leaves_over() {
        // the default window: the title, the text, the hint and the margins take about 280 px,
        // which leaves the rest of the page for the steps
        assert_eq!(max_steps_height(610, 280), 330);
        // on a full-height window every row fits
        assert_eq!(max_steps_height(1080, 280), 800);
        // a window that cannot even hold the fixed part still leaves a usable list
        assert_eq!(max_steps_height(200, 280), MIN_STEPS_HEIGHT);
    }
}
