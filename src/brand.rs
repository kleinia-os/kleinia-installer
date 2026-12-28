//! The brand surfaces: the mark as a cropped backdrop, and the full-window layout built on it.

use crate::prelude::*;
use gtk::{gdk, glib, graphene, subclass::prelude::*};
use std::cell::{Cell, OnceCell, RefCell};

const MARK_URI: &str = "resource:///com/fyralabs/Readymade/kleinia-mark.svg";
/// Rendered large enough to stay sharp on a full-screen window.
const MARK_TEXTURE_SIZE: i32 = 1024;
/// Width of the mark relative to its height.
const MARK_ASPECT: f64 = 230.69 / 400.0;
const MARK_OPACITY: f64 = 0.13;
const DRIFT_MS: u32 = 14_000;

/// How the mark is cropped by the surface behind it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Crop {
    /// For a surface that fills the window: the mark runs off the right edge.
    #[default]
    Window,
    /// For a tall panel: the mark starts inside the panel and runs off to the right.
    Panel,
}

impl Crop {
    /// Height, left edge and top edge of the mark on a surface of the given size.
    fn place(self, width: f64, height: f64) -> (f64, f64, f64) {
        match self {
            Self::Window => {
                let mark = height * 1.5;
                (mark, width * 1.06 - mark * MARK_ASPECT, height * -0.22)
            }
            Self::Panel => (height * 1.25, width * 0.18, height * -0.18),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BrandMark {
        pub(super) crop: Cell<Crop>,
        pub(super) mark: OnceCell<gtk::IconPaintable>,
        /// From 0, the resting position, to 1.
        pub(super) drift: Cell<f64>,
        pub(super) animation: RefCell<Option<adw::TimedAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BrandMark {
        const NAME: &'static str = "KleiniaBrandMark";
        type Type = super::BrandMark;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("brandmark");
            // purely decorative
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for BrandMark {
        fn constructed(&self) {
            self.parent_constructed();
            let widget = self.obj();
            widget.set_overflow(gtk::Overflow::Hidden);
            widget.set_can_target(false);
            widget.set_hexpand(true);
            widget.set_vexpand(true);
        }
    }

    impl WidgetImpl for BrandMark {
        #[allow(clippy::cast_possible_truncation)]
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let mark = self.mark.get_or_init(|| {
                gtk::IconPaintable::for_file(
                    &gtk::gio::File::for_uri(MARK_URI),
                    MARK_TEXTURE_SIZE,
                    widget.scale_factor(),
                )
            });
            let (height, left, top) = self
                .crop
                .get()
                .place(widget.width().into(), widget.height().into());
            let width = height * MARK_ASPECT;
            let drift = self.drift.get();
            let scale = 1.0 + 0.06 * drift;
            let center_x = left + width * (0.5 - 0.05 * drift);
            let center_y = top + height * (0.5 + 0.04 * drift);
            // the image is a square with the mark in the middle
            let size = height * scale;

            snapshot.push_opacity(MARK_OPACITY);
            snapshot.translate(&graphene::Point::new(
                (center_x - size / 2.0) as f32,
                (center_y - size / 2.0) as f32,
            ));
            mark.snapshot(snapshot.upcast_ref::<gdk::Snapshot>(), size, size);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct BrandMark(ObjectSubclass<imp::BrandMark>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for BrandMark {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl BrandMark {
    pub fn set_crop(&self, crop: Crop) {
        self.imp().crop.set(crop);
        self.queue_draw();
    }

    /// Let the mark drift slowly to a new resting position, once. It jumps there straight away
    /// when animations are turned off.
    pub fn drift(&self) {
        let mark = self.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |value| {
            if let Some(mark) = mark.upgrade() {
                mark.imp().drift.set(value);
                mark.queue_draw();
            }
        });
        let animation = adw::TimedAnimation::builder()
            .widget(self)
            .value_from(0.0)
            .value_to(1.0)
            .duration(DRIFT_MS)
            .easing(adw::Easing::EaseInOutSine)
            .target(&target)
            .build();
        animation.play();
        self.imp().animation.replace(Some(animation));
    }
}

/// A full-window brand surface with a title, a line of text and room for more below them.
#[relm4::widget_template(pub)]
impl WidgetTemplate for BrandView {
    view! {
        adw::ToolbarView {
            add_css_class: "brand",
            set_extend_content_to_top_edge: true,

            #[name = "header"]
            add_top_bar = &adw::HeaderBar {
                set_show_title: false,
            },

            #[wrap(Some)]
            set_content = &gtk::Overlay {
                #[name = "mark"]
                #[wrap(Some)]
                set_child = &BrandMark {},

                add_overlay = &gtk::ScrolledWindow {
                    set_hscrollbar_policy: gtk::PolicyType::Never,

                    #[name = "content"]
                    gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_valign: gtk::Align::End,
                        set_vexpand: true,
                        set_margin_top: 60,
                        set_margin_bottom: 54,
                        set_margin_horizontal: 54,

                        #[name = "title"]
                        gtk::Label {
                            add_css_class: "brand-title",
                            set_accessible_role: gtk::AccessibleRole::Heading,
                            set_xalign: 0.0,
                            set_wrap: true,
                            set_wrap_mode: gtk::pango::WrapMode::WordChar,
                        },
                        #[name = "body"]
                        gtk::Label {
                            add_css_class: "brand-body",
                            set_halign: gtk::Align::Start,
                            set_xalign: 0.0,
                            set_wrap: true,
                            set_natural_wrap_mode: gtk::NaturalWrapMode::None,
                            set_max_width_chars: 44,
                            set_margin_top: 12,
                            set_margin_bottom: 30,
                        },
                    },
                },
            },
        }
    }
}
