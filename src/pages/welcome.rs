use crate::{brand::BrandView, prelude::*, step::when_shown};

pub struct WelcomePage;

#[derive(Debug)]
pub enum WelcomePageMsg {
    Update,
}

#[relm4::component(pub)]
impl SimpleComponent for WelcomePage {
    type Init = ();
    type Input = WelcomePageMsg;
    type Output = AppMsg;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Welcome.tag()),
            #[watch]
            set_title: &t!("page-welcome"),

            #[wrap(Some)]
            #[template]
            set_child = &BrandView {
                #[template_child]
                title {
                    set_label: CONFIG.read().distro.title(),
                },
                #[template_child]
                body {
                    #[watch]
                    set_label: &t!("page-welcome-desc"),
                },
                #[template_child]
                content {
                    gtk::Box {
                        set_spacing: 12,

                        #[name = "install"]
                        gtk::Button {
                            add_css_class: "pill",
                            add_css_class: "brand-primary",
                            #[watch]
                            set_label: &t!("page-welcome-install", distro = CONFIG.read().distro.short_name()),
                            connect_clicked[sender] => move |_| {
                                sender.output(AppMsg::GoTo(Page::Destination)).unwrap();
                            },
                        },
                        gtk::Button {
                            add_css_class: "pill",
                            #[watch]
                            set_label: &t!("page-welcome-try"),
                            connect_clicked[sender] => move |_| {
                                sender.output(AppMsg::Quit).unwrap();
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
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = Self;
        let widgets = view_output!();
        when_shown(&root, Some(&widgets.install), &widgets.install);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| WelcomePageMsg::Update);
        ComponentParts { model, widgets }
    }
}
