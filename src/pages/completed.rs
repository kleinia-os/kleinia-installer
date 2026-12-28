use crate::{brand::BrandView, prelude::*, step::when_shown, system};

pub struct CompletedPage;

#[derive(Debug)]
pub enum CompletedPageMsg {
    Update,
    Restart,
}

#[relm4::component(pub)]
impl Component for CompletedPage {
    type Init = ();
    type Input = CompletedPageMsg;
    type Output = AppMsg;
    type CommandOutput = Result<()>;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::Completed.tag()),
            #[watch]
            set_title: &t!("page-completed"),

            #[wrap(Some)]
            #[template]
            set_child = &BrandView {
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-completed-title"),
                },
                #[template_child]
                body {
                    #[watch]
                    set_label: &t!("page-completed-desc"),
                },
                #[template_child]
                content {
                    gtk::Box {
                        set_spacing: 12,

                        #[name = "restart"]
                        gtk::Button {
                            add_css_class: "pill",
                            add_css_class: "brand-primary",
                            #[watch]
                            set_label: &t!("page-completed-reboot"),
                            connect_clicked => CompletedPageMsg::Restart,
                        },
                        gtk::Button {
                            add_css_class: "pill",
                            #[watch]
                            set_label: &t!("page-completed-close"),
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
        when_shown(&root, Some(&widgets.restart), &widgets.restart);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| CompletedPageMsg::Update);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, _: &Self::Root) {
        match message {
            CompletedPageMsg::Update => {}
            CompletedPageMsg::Restart => sender.spawn_oneshot_command(system::restart),
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        _: &Self::Root,
    ) {
        if let Err(err) = message {
            tracing::error!(?err, "Cannot restart");
            sender
                .output(AppMsg::Toast(t!("page-completed-reboot-failed")))
                .unwrap();
        }
    }
}
