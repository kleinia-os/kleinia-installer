use crate::{
    prelude::*,
    step::{Notice, StepView, when_shown},
};
use libreadymade::backend::postinstall::hostname::valid_hostname;

pub struct HostnamePage {
    /// What is in the entry, exactly as it was typed.
    name: String,
}

impl HostnamePage {
    /// The name that would be installed: surrounding blanks removed and lowercase, or `None`
    /// when the user left the entry empty and wants the default name of the system.
    fn name(&self) -> Option<String> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| name.to_lowercase())
    }

    /// Whether the name can be installed.
    ///
    /// The entry is case insensitive, as the device name of GNOME Settings → About: the check
    /// runs on the lowercase form that is stored, so typing `Kleinia` accepts the name and
    /// installs `kleinia`. `name()` already returns that lowercase form, and systemd reads
    /// `/etc/hostname` the same way.
    fn can_continue(&self) -> bool {
        self.name().is_none_or(|name| valid_hostname(&name))
    }
}

#[derive(Debug)]
pub enum HostnamePageMsg {
    Update,
    Name(String),
    Next,
}

#[relm4::component(pub)]
impl SimpleComponent for HostnamePage {
    type Init = ();
    type Input = HostnamePageMsg;
    type Output = AppMsg;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Hostname.tag()),
            #[watch]
            set_title: &t!("page-hostname"),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-hostname-title"),
                },
                #[template_child]
                subtitle {
                    #[watch]
                    set_label: &t!("page-hostname-subtitle"),
                },
                #[template_child]
                content {
                    gtk::Box {
                        set_orientation: gtk::Orientation::Vertical,
                        set_spacing: 12,

                        gtk::ListBox {
                            add_css_class: "boxed-list",
                            set_selection_mode: gtk::SelectionMode::None,

                            #[name = "entry"]
                            adw::EntryRow {
                                #[watch]
                                set_title: &t!("page-hostname-entry"),
                                set_activates_default: true,
                                connect_changed[sender] => move |row| {
                                    sender.input(HostnamePageMsg::Name(row.text().into()));
                                },
                            },
                        },
                        #[template]
                        Notice {
                            #[watch]
                            set_visible: !model.can_continue(),
                            #[template_child]
                            title {
                                set_visible: false,
                            },
                            #[template_child]
                            body {
                                #[watch]
                                set_label: &t!("page-hostname-hint-invalid"),
                            },
                        },
                    },
                },
                #[template_child]
                actions {
                    #[name = "next"]
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        #[watch]
                        set_sensitive: model.can_continue(),
                        #[watch]
                        set_label: &t!("next"),
                        connect_clicked => HostnamePageMsg::Next,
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
            name: String::new(),
        };
        let widgets = view_output!();
        when_shown(&root, Some(&widgets.next), &widgets.entry);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| HostnamePageMsg::Update);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            HostnamePageMsg::Update => {}
            HostnamePageMsg::Name(name) => self.name = name,
            HostnamePageMsg::Next => {
                if !self.can_continue() {
                    return;
                }
                APPLICATION_STATE.write().hostname = self.name();
                sender.output(AppMsg::GoTo(Page::Confirmation)).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(name: &str) -> HostnamePage {
        HostnamePage {
            name: name.to_owned(),
        }
    }

    #[test]
    fn an_empty_name_means_the_default() {
        assert_eq!(page("").name(), None);
        assert_eq!(page("   ").name(), None);
        assert!(page("").can_continue());
    }

    #[test]
    fn the_name_is_stored_without_blanks() {
        assert_eq!(page(" my-kleinia ").name().as_deref(), Some("my-kleinia"));
        assert!(page(" my-kleinia ").can_continue());
    }

    #[test]
    fn a_name_is_lowercased_before_it_is_checked() {
        let page = page("My-Kleinia");
        assert!(page.can_continue());
        assert_eq!(page.name().as_deref(), Some("my-kleinia"));
    }

    #[test]
    fn a_name_systemd_would_rewrite_is_refused() {
        for name in ["my_kleinia", "my.kleinia", "-kleinia", "kleinia-"] {
            assert!(!page(name).can_continue(), "`{name}` should be refused");
        }
    }
}
