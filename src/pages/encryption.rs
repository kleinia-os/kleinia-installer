use crate::{
    prelude::*,
    step::{Notice, StepView, when_shown},
    system,
};

const MIN_PASSWORD_CHARS: usize = 8;
/// Below this strength, a longer password is suggested.
const STRONG: f64 = 75.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hint {
    Empty,
    Short { missing: usize },
    Repeat,
    Mismatch,
    Fair,
    Strong,
}

impl Hint {
    /// Whether the installation can go on with this password.
    const fn is_acceptable(self) -> bool {
        matches!(self, Self::Fair | Self::Strong)
    }

    fn text(self) -> String {
        match self {
            Self::Empty => t!("page-encryption-hint-empty"),
            Self::Short { missing } => t!("page-encryption-hint-short", missing = missing),
            Self::Repeat => t!("page-encryption-hint-repeat"),
            Self::Mismatch => t!("page-encryption-hint-mismatch"),
            Self::Fair => t!("page-encryption-hint-fair"),
            Self::Strong => t!("page-encryption-hint-strong"),
        }
    }
}

fn check(password: &str, repeated: &str) -> Hint {
    let length = password.chars().count();
    if length == 0 {
        Hint::Empty
    } else if length < MIN_PASSWORD_CHARS {
        Hint::Short {
            missing: MIN_PASSWORD_CHARS - length,
        }
    } else if repeated.is_empty() {
        Hint::Repeat
    } else if password != repeated {
        Hint::Mismatch
    } else if strength(password) < STRONG {
        Hint::Fair
    } else {
        Hint::Strong
    }
}

/// A rough estimate from 0 to 100 that mostly rewards length.
#[allow(clippy::cast_precision_loss)]
fn strength(password: &str) -> f64 {
    let bonus = |kind: fn(char) -> bool, points: f64| {
        if password.contains(kind) { points } else { 0.0 }
    };
    let length = password.chars().count() as f64;
    (length * 6.0
        + bonus(char::is_uppercase, 10.0)
        + bonus(char::is_numeric, 10.0)
        + bonus(|c| !c.is_alphanumeric(), 15.0))
    .min(100.0)
}

pub struct EncryptionPage {
    encrypt: bool,
    has_tpm2: bool,
    tpm: bool,
    password: String,
    repeated: String,
}

impl EncryptionPage {
    fn hint(&self) -> Hint {
        check(&self.password, &self.repeated)
    }

    fn can_continue(&self) -> bool {
        !self.encrypt || self.hint().is_acceptable()
    }
}

#[derive(Debug)]
pub enum EncryptionPageMsg {
    Update,
    Encrypt(bool),
    Tpm(bool),
    Password(String),
    Repeated(String),
    Next,
}

#[relm4::component(pub)]
impl SimpleComponent for EncryptionPage {
    type Init = ();
    type Input = EncryptionPageMsg;
    type Output = AppMsg;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Encryption.tag()),
            #[watch]
            set_title: &t!("page-encryption"),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-encryption-title"),
                },
                #[template_child]
                subtitle {
                    #[watch]
                    set_label: &t!("page-encryption-subtitle"),
                },
                #[template_child]
                content {
                    gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,

                        #[name = "encrypt"]
                        adw::SwitchRow {
                            #[watch]
                            set_title: &t!("page-encryption-switch"),
                            #[watch]
                            set_subtitle: &t!("page-encryption-switch-desc"),
                            connect_active_notify[sender] => move |row| {
                                sender.input(EncryptionPageMsg::Encrypt(row.is_active()));
                            },
                        },
                        adw::SwitchRow {
                            #[watch]
                            set_visible: model.encrypt && model.has_tpm2,
                            set_active: model.tpm,
                            #[watch]
                            set_title: &t!("page-encryption-tpm"),
                            #[watch]
                            set_subtitle: &t!("page-encryption-tpm-desc"),
                            connect_active_notify[sender] => move |row| {
                                sender.input(EncryptionPageMsg::Tpm(row.is_active()));
                            },
                        },
                    },
                    gtk::Revealer {
                        #[watch]
                        set_reveal_child: model.encrypt,
                        #[watch]
                        set_visible: model.encrypt,

                        gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            set_spacing: 12,

                            gtk::ListBox {
                                add_css_class: "boxed-list",
                                set_selection_mode: gtk::SelectionMode::None,

                                #[name = "password"]
                                adw::PasswordEntryRow {
                                    #[watch]
                                    set_title: &t!("page-encryption-password"),
                                    set_activates_default: true,
                                    connect_changed[sender] => move |row| {
                                        sender.input(EncryptionPageMsg::Password(row.text().into()));
                                    },
                                },
                                adw::PasswordEntryRow {
                                    #[watch]
                                    set_title: &t!("page-encryption-repeat"),
                                    set_activates_default: true,
                                    connect_changed[sender] => move |row| {
                                        sender.input(EncryptionPageMsg::Repeated(row.text().into()));
                                    },
                                },
                            },
                            gtk::LevelBar {
                                set_max_value: 100.0,
                                #[watch]
                                set_value: strength(&model.password),
                                #[watch]
                                set_tooltip_text: Some(&t!("page-encryption-strength")),
                            },
                            gtk::Label {
                                add_css_class: "caption",
                                add_css_class: "dimmed",
                                set_xalign: 0.0,
                                set_wrap: true,
                                #[watch]
                                set_label: &model.hint().text(),
                            },
                            #[template]
                            Notice {
                                #[template_child]
                                title {
                                    set_visible: false,
                                },
                                #[template_child]
                                body {
                                    #[watch]
                                    set_label: &t!("page-encryption-warning"),
                                },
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
                        connect_clicked => EncryptionPageMsg::Next,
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
        let has_tpm2 = system::has_tpm2();
        let model = Self {
            encrypt: false,
            has_tpm2,
            tpm: has_tpm2,
            password: String::new(),
            repeated: String::new(),
        };
        let widgets = view_output!();
        when_shown(&root, Some(&widgets.next), &widgets.encrypt);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| EncryptionPageMsg::Update);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            EncryptionPageMsg::Update => {}
            EncryptionPageMsg::Encrypt(encrypt) => self.encrypt = encrypt,
            EncryptionPageMsg::Tpm(tpm) => self.tpm = tpm,
            EncryptionPageMsg::Password(password) => self.password = password,
            EncryptionPageMsg::Repeated(repeated) => self.repeated = repeated,
            EncryptionPageMsg::Next => {
                if !self.can_continue() {
                    return;
                }
                let mut state = APPLICATION_STATE.write();
                state.encrypt = self.encrypt;
                state.tpm = self.encrypt && self.tpm;
                state.encryption_key = self.encrypt.then(|| self.password.clone());
                drop(state);
                sender.output(AppMsg::GoTo(Page::Confirmation)).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_need_eight_matching_characters() {
        assert_eq!(check("", ""), Hint::Empty);
        assert_eq!(check("seven77", "seven77"), Hint::Short { missing: 1 });
        // characters count, not bytes
        assert_eq!(check("密码密码", "密码密码"), Hint::Short { missing: 4 });
        assert_eq!(check("eight888", ""), Hint::Repeat);
        assert_eq!(check("eight888", "eight88"), Hint::Mismatch);
        assert_eq!(check("eight888", "eight888"), Hint::Fair);
        assert_eq!(
            check("Correct horse 9 battery", "Correct horse 9 battery"),
            Hint::Strong
        );
    }

    #[test]
    fn only_matching_passwords_are_acceptable() {
        assert!(check("eight888", "eight888").is_acceptable());
        for (password, repeated) in [("", ""), ("short", "short"), ("eight888", "eight889")] {
            assert!(!check(password, repeated).is_acceptable());
        }
    }
}
