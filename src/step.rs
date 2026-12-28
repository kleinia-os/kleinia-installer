//! The layout shared by the pages that ask a question.

use crate::{prelude::*, system::DiskProblem};

/// One centred question, its controls in `content` and the way forward in `actions`.
#[relm4::widget_template(pub)]
impl WidgetTemplate for StepView {
    view! {
        adw::ToolbarView {
            add_top_bar = &adw::HeaderBar {
                set_show_title: false,
            },

            #[wrap(Some)]
            set_content = &gtk::ScrolledWindow {
                set_hscrollbar_policy: gtk::PolicyType::Never,

                adw::Clamp {
                    set_maximum_size: 560,
                    set_tightening_threshold: 560,

                    #[name = "content"]
                    gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_valign: gtk::Align::Center,
                        set_spacing: 24,
                        set_margin_vertical: 12,
                        set_margin_horizontal: 24,

                        #[name = "icon"]
                        gtk::Image {
                            add_css_class: "dimmed",
                            set_pixel_size: 96,
                            set_visible: false,
                            set_accessible_role: gtk::AccessibleRole::Presentation,
                        },
                        gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            set_spacing: 6,

                            #[name = "title"]
                            gtk::Label {
                                add_css_class: "title-1",
                                set_accessible_role: gtk::AccessibleRole::Heading,
                                set_justify: gtk::Justification::Center,
                                set_wrap: true,
                                set_wrap_mode: gtk::pango::WrapMode::WordChar,
                            },
                            #[name = "subtitle"]
                            gtk::Label {
                                add_css_class: "dimmed",
                                set_justify: gtk::Justification::Center,
                                set_wrap: true,
                            },
                        },
                    },
                },
            },

            #[name = "actions"]
            add_bottom_bar = &gtk::Box {
                set_halign: gtk::Align::Center,
                set_spacing: 12,
                set_margin_top: 12,
                set_margin_bottom: 24,
            },
        }
    }
}

/// A warning with an optional button next to it.
#[relm4::widget_template(pub)]
impl WidgetTemplate for Notice {
    view! {
        gtk::Box {
            add_css_class: "notice",
            set_spacing: 12,

            gtk::Image {
                set_icon_name: Some("dialog-warning-symbolic"),
                set_valign: gtk::Align::Start,
                set_margin_top: 2,
                set_accessible_role: gtk::AccessibleRole::Presentation,
            },
            gtk::Box {
                set_orientation: gtk::Orientation::Vertical,
                set_valign: gtk::Align::Center,
                set_hexpand: true,
                set_spacing: 2,

                #[name = "title"]
                gtk::Label {
                    add_css_class: "heading",
                    set_xalign: 0.0,
                    set_wrap: true,
                    set_wrap_mode: gtk::pango::WrapMode::WordChar,
                },
                #[name = "body"]
                gtk::Label {
                    set_xalign: 0.0,
                    set_wrap: true,
                    set_wrap_mode: gtk::pango::WrapMode::WordChar,
                },
            },
            #[name = "button"]
            gtk::Button {
                set_valign: gtk::Align::Center,
                set_visible: false,
            },
        }
    }
}

/// Why a disk is unavailable: a title, what to do about it, and whether unmounting would help.
pub fn describe_problem(disk: &str, problem: &DiskProblem) -> (String, String, bool) {
    let disk = disk.to_owned();
    match problem {
        DiskProblem::Mounted(mounts) => (
            t!("problem-title", disk = disk),
            t!("problem-mounted-at", mountpoint = mountpoints(mounts)),
            true,
        ),
        DiskProblem::OpenBy(processes) => (
            t!("problem-title", disk = disk),
            t!(
                "problem-open",
                processes = processes
                    .iter()
                    .map(|process| format!("{} ({})", process.name, process.pid))
                    .join(", ")
            ),
            false,
        ),
        DiskProblem::CheckFailed(reason) => (
            t!("problem-check-failed", disk = disk),
            reason.clone(),
            false,
        ),
    }
}

pub fn mountpoints(mounts: &[crate::system::MountedAt]) -> String {
    mounts
        .iter()
        .map(|mount| mount.mountpoint.display().to_string())
        .join(", ")
}

/// Each time `page` is shown, move the focus to `focus` and make Enter press `default`.
pub fn when_shown(
    page: &adw::NavigationPage,
    default: Option<&gtk::Button>,
    focus: &impl IsA<gtk::Widget>,
) {
    let (default, focus) = (default.cloned(), focus.clone());
    let prepare = move |page: &adw::NavigationPage| {
        if let Some(window) = page.root().and_downcast::<gtk::Window>() {
            window.set_default_widget(default.as_ref());
        }
        focus.grab_focus();
    };
    // the first page is not reported as shown once the window appears, only as mapped
    page.connect_map(prepare.clone());
    page.connect_shown(prepare);
}

/// A row that shows a value which can't be changed here.
pub fn value_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(gtk::glib::markup_escape_text(title))
        .activatable(false)
        .focusable(false)
        .build();
    row.add_suffix(
        &gtk::Label::builder()
            .label(value)
            .css_classes(["dimmed"])
            .xalign(1.0)
            .justify(gtk::Justification::Right)
            .wrap(true)
            .natural_wrap_mode(gtk::NaturalWrapMode::None)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build(),
    );
    row
}

/// Sends a message at a regular interval until it is dropped.
pub struct Ticker(Option<gtk::glib::SourceId>);

impl Ticker {
    pub fn new<M: 'static>(
        interval: std::time::Duration,
        sender: &relm4::Sender<M>,
        message: impl Fn() -> M + 'static,
    ) -> Self {
        let sender = sender.clone();
        Self(Some(gtk::glib::timeout_add_local(interval, move || {
            sender.emit(message());
            gtk::glib::ControlFlow::Continue
        })))
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        if let Some(source) = self.0.take() {
            source.remove();
        }
    }
}
