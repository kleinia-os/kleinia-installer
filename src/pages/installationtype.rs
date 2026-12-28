use crate::{
    app::page_for,
    cfg::InstallationType,
    prelude::*,
    step::{StepView, when_shown},
};

/// Lets the user choose between the installation types that the configuration allows. It is
/// skipped if there is only one.
pub struct InstallationTypePage {
    rows: Vec<(InstallationType, adw::ActionRow)>,
}

#[derive(Debug)]
pub enum InstallationTypePageMsg {
    Update,
    Next,
}

#[relm4::component(pub)]
impl SimpleComponent for InstallationTypePage {
    type Init = ();
    type Input = InstallationTypePageMsg;
    type Output = AppMsg;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::InstallationType.tag()),
            #[watch]
            set_title: &t!("page-installationtype"),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-installationtype-title"),
                },
                #[template_child]
                subtitle {
                    #[watch]
                    set_label: &APPLICATION_STATE.read().disk_model(),
                },
                #[template_child]
                content {
                    #[local_ref]
                    list -> gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,
                    },
                },
                #[template_child]
                actions {
                    #[name = "next"]
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        #[watch]
                        set_sensitive: APPLICATION_STATE.read().installation_type.is_some(),
                        #[watch]
                        set_label: &t!("next"),
                        connect_clicked => InstallationTypePageMsg::Next,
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
        let list = &gtk::ListBox::new();
        let group = gtk::CheckButton::new();
        let rows = (CONFIG.read().install.allowed_installtypes.iter())
            .map(|&installation_type| {
                let radio = gtk::CheckButton::builder()
                    .group(&group)
                    .valign(gtk::Align::Center)
                    .build();
                radio.connect_toggled(move |radio| {
                    if radio.is_active() {
                        APPLICATION_STATE.write().installation_type = Some(installation_type);
                    }
                });
                let row = adw::ActionRow::builder()
                    .activatable_widget(&radio)
                    // the playbook has no way to install next to another system
                    .sensitive(!matches!(installation_type, InstallationType::DualBoot(_)))
                    .build();
                row.add_prefix(&radio);
                list.append(&row);
                (installation_type, row)
            })
            .collect();

        let model = Self { rows };
        model.translate();
        let widgets = view_output!();
        when_shown(&root, Some(&widgets.next), list);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| InstallationTypePageMsg::Update);

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            InstallationTypePageMsg::Update => self.translate(),
            InstallationTypePageMsg::Next => {
                let selected = APPLICATION_STATE.read().installation_type;
                if let Some(installation_type) = selected {
                    if installation_type == InstallationType::Custom {
                        // the partitions are used as they are
                        APPLICATION_STATE.write().encrypt = false;
                    }
                    sender
                        .output(AppMsg::GoTo(page_for(installation_type)))
                        .unwrap();
                }
            }
        }
    }
}

impl InstallationTypePage {
    fn translate(&self) {
        for (installation_type, row) in &self.rows {
            row.set_title(&installation_type_name(*installation_type));
            row.set_subtitle(&match installation_type {
                InstallationType::WholeDisk => t!("page-installationtype-entire-desc"),
                InstallationType::ChromebookInstall => t!("page-installationtype-chromebook-desc"),
                InstallationType::Custom => t!("page-installationtype-custom-desc"),
                InstallationType::DualBoot(_) => t!("page-installationtype-dual-desc"),
            });
        }
    }
}

pub fn installation_type_name(installation_type: InstallationType) -> String {
    match installation_type {
        InstallationType::WholeDisk => t!("page-installationtype-entire"),
        InstallationType::ChromebookInstall => t!("page-installationtype-chromebook"),
        InstallationType::Custom => t!("page-installationtype-custom"),
        InstallationType::DualBoot(_) => t!("page-installationtype-dual"),
    }
}
