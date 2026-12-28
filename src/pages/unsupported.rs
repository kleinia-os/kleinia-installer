use crate::{prelude::*, step::StepView};

/// Shown instead of everything else when the system can't start on this computer.
pub struct UnsupportedPage;

#[relm4::component(pub)]
impl SimpleComponent for UnsupportedPage {
    type Init = ();
    type Input = ();
    type Output = AppMsg;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Unsupported.tag()),
            #[watch]
            set_title: &t!("page-unsupported"),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                content {
                    adw::StatusPage {
                        set_icon_name: Some("computer-fail-symbolic"),
                        #[watch]
                        set_title: &t!("page-unsupported-title", distro = CONFIG.read().distro.short_name()),
                        #[watch]
                        set_description: Some(&t!("err-no-bios", distro = CONFIG.read().distro.short_name())),
                    },
                },
                #[template_child]
                actions {
                    gtk::Button {
                        add_css_class: "pill",
                        #[watch]
                        set_label: &t!("page-unsupported-quit"),
                        connect_clicked[sender] => move |_| {
                            sender.output(AppMsg::Quit).unwrap();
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
        let model = Self;
        let widgets = view_output!();
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| ());
        ComponentParts { model, widgets }
    }
}
