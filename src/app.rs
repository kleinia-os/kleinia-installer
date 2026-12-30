use crate::{
    cfg::InstallationType,
    pages::{
        completed::CompletedPage, confirmation::ConfirmationPage, destination::DestinationPage,
        encryption::EncryptionPage, failure::FailurePage, failure::FailurePageMsg,
        hostname::HostnamePage, installation::InstallationPage, installation::InstallationPageMsg,
        installationtype::InstallationTypePage, installcustom::InstallCustomPage,
        language::LanguagePage, unsupported::UnsupportedPage, welcome::WelcomePage,
    },
    prelude::*,
    system::{self, InstallFailure, InstallRequest},
};

/// Below this size, the brand pages use smaller type.
const COMPACT_CONDITION: &str = "max-width: 780sp or max-height: 560sp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Language,
    Welcome,
    Destination,
    InstallationType,
    InstallCustom,
    Encryption,
    Hostname,
    Confirmation,
    Installation,
    Completed,
    Failure,
    Unsupported,
}

impl Page {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::Welcome => "welcome",
            Self::Destination => "destination",
            Self::InstallationType => "installation-type",
            Self::InstallCustom => "install-custom",
            Self::Encryption => "encryption",
            Self::Hostname => "hostname",
            Self::Confirmation => "confirmation",
            Self::Installation => "installation",
            Self::Completed => "completed",
            Self::Failure => "failure",
            Self::Unsupported => "unsupported",
        }
    }
}

/// The page that asks for the details of an installation type.
pub const fn page_for(installation_type: InstallationType) -> Page {
    match installation_type {
        InstallationType::WholeDisk | InstallationType::ChromebookInstall => Page::Encryption,
        InstallationType::Custom => Page::InstallCustom,
        InstallationType::DualBoot(_) => Page::InstallationType,
    }
}

/// Whether the installer can be closed, and what has to be said about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Choosing,
    Installing,
    Ended,
}

pub struct AppModel {
    nav: adw::NavigationView,
    toasts: adw::ToastOverlay,
    stage: Stage,
    /// The pages to go back to if the installation fails.
    history: Vec<adw::NavigationPage>,
    install_custom: Controller<InstallCustomPage>,
    installation: Controller<InstallationPage>,
    failure: Controller<FailurePage>,
    /// Keeps the controllers of the other pages alive.
    _pages: Vec<Box<dyn std::any::Any>>,
}

#[derive(Debug)]
pub enum AppMsg {
    /// The choices or the language changed.
    Update,
    GoTo(Page),
    /// The user wants to close the window.
    CloseRequested,
    Quit,
    Toast(String),
    StartInstallation,
    InstallationEnded(Result<(), InstallFailure>),
    /// Leave the failure page and go back to the confirmation.
    Retry,
}

#[relm4::component(pub)]
impl SimpleComponent for AppModel {
    type Init = ();
    type Input = AppMsg;
    type Output = ();

    view! {
        #[name = "window"]
        adw::ApplicationWindow {
            #[watch]
            set_title: Some(&t!("window-title", distro = CONFIG.read().distro.short_name())),
            set_default_size: (900, 620),
            set_size_request: (640, 480),
            connect_close_request[sender] => move |_| {
                sender.input(AppMsg::CloseRequested);
                gtk::glib::Propagation::Stop
            },

            #[local_ref]
            toasts -> adw::ToastOverlay {
                #[local_ref]
                nav -> adw::NavigationView {},
            },
        }
    }

    fn init(
        (): Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let nav = &adw::NavigationView::new();
        let toasts = &adw::ToastOverlay::new();

        let install_custom = add_page::<InstallCustomPage>(nav, &sender);
        let installation = add_page::<InstallationPage>(nav, &sender);
        let failure = add_page::<FailurePage>(nav, &sender);
        let pages: Vec<Box<dyn std::any::Any>> = vec![
            Box::new(add_page::<LanguagePage>(nav, &sender)),
            Box::new(add_page::<WelcomePage>(nav, &sender)),
            Box::new(add_page::<DestinationPage>(nav, &sender)),
            Box::new(add_page::<InstallationTypePage>(nav, &sender)),
            Box::new(add_page::<EncryptionPage>(nav, &sender)),
            Box::new(add_page::<HostnamePage>(nav, &sender)),
            Box::new(add_page::<ConfirmationPage>(nav, &sender)),
            Box::new(add_page::<CompletedPage>(nav, &sender)),
            Box::new(add_page::<UnsupportedPage>(nav, &sender)),
        ];

        let bootable = CONFIG.read().distro.bios_support || system::is_uefi();
        let first_page = if !bootable {
            Page::Unsupported
        } else if CONFIG.read().no_langpage {
            Page::Welcome
        } else {
            Page::Language
        };
        nav.replace_with_tags(&[first_page.tag()]);

        let model = Self {
            nav: nav.clone(),
            toasts: toasts.clone(),
            stage: if bootable {
                Stage::Choosing
            } else {
                Stage::Ended
            },
            history: vec![],
            install_custom,
            installation,
            failure,
            _pages: pages,
        };

        let widgets = view_output!();

        let compact = adw::Breakpoint::new(
            adw::BreakpointCondition::parse(COMPACT_CONDITION).expect("valid condition"),
        );
        let window = widgets.window.clone();
        compact.connect_apply(move |_| window.add_css_class("compact"));
        let window = widgets.window.clone();
        compact.connect_unapply(move |_| window.remove_css_class("compact"));
        widgets.window.add_breakpoint(compact);

        // the title follows the language
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| AppMsg::Update);

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            AppMsg::Update => {}
            AppMsg::GoTo(page) => self.nav.push_by_tag(page.tag()),
            AppMsg::CloseRequested => self.confirm_close(&sender),
            AppMsg::Quit => relm4::main_application().quit(),
            AppMsg::Toast(text) => self.toasts.add_toast(
                adw::Toast::builder()
                    .title(gtk::glib::markup_escape_text(&text))
                    .build(),
            ),
            AppMsg::StartInstallation => {
                let state = APPLICATION_STATE.read().clone();
                let custom_mounts = (state.installation_type == Some(InstallationType::Custom))
                    .then(|| self.install_custom.model().mounts());
                self.stage = Stage::Installing;
                self.history = (self.nav.navigation_stack().iter())
                    .filter_map(Result::ok)
                    .collect();
                self.nav.replace_with_tags(&[Page::Installation.tag()]);
                self.installation
                    .emit(InstallationPageMsg::Start(Box::new(InstallRequest {
                        state,
                        config: CONFIG.read().clone(),
                        custom_mounts,
                    })));
            }
            AppMsg::InstallationEnded(Ok(())) => {
                self.stage = Stage::Ended;
                self.close_dialog();
                self.nav.replace_with_tags(&[Page::Completed.tag()]);
            }
            AppMsg::InstallationEnded(Err(failure)) => {
                self.stage = Stage::Ended;
                self.close_dialog();
                self.failure.emit(FailurePageMsg::Show(failure));
                self.nav.replace_with_tags(&[Page::Failure.tag()]);
            }
            AppMsg::Retry => {
                self.stage = Stage::Choosing;
                self.nav.replace(&self.history);
            }
        }
    }
}

impl AppModel {
    fn open_dialog(&self) -> Option<adw::Dialog> {
        self.nav
            .root()
            .and_downcast::<adw::ApplicationWindow>()?
            .visible_dialog()
    }

    /// An open question about closing no longer applies once the installation has ended.
    fn close_dialog(&self) {
        if let Some(dialog) = self.open_dialog() {
            dialog.force_close();
        }
    }

    fn confirm_close(&self, sender: &ComponentSender<Self>) {
        if self.open_dialog().is_some() {
            return;
        }
        let dialog = match self.stage {
            Stage::Ended => {
                sender.input(AppMsg::Quit);
                return;
            }
            Stage::Installing => {
                let dialog = adw::AlertDialog::new(
                    Some(&t!("quit-busy-title")),
                    Some(&t!("quit-busy-body")),
                );
                dialog.add_response("stay", &t!("quit-busy-ok"));
                dialog
            }
            Stage::Choosing => {
                let dialog = adw::AlertDialog::new(Some(&t!("quit-title")), Some(&t!("quit-body")));
                dialog.add_responses(&[("stay", &t!("quit-stay")), ("leave", &t!("quit-leave"))]);
                dialog
            }
        };
        dialog.set_default_response(Some("stay"));
        dialog.set_close_response("stay");
        let sender = sender.clone();
        dialog.connect_response(Some("leave"), move |_, _| sender.input(AppMsg::Quit));
        dialog.present(Some(&self.nav));
    }
}

/// Start the component of a page and register the page under its tag.
fn add_page<C>(nav: &adw::NavigationView, sender: &ComponentSender<AppModel>) -> Controller<C>
where
    C: Component<Init = (), Output = AppMsg>,
    C::Root: IsA<adw::NavigationPage>,
{
    let page = C::builder()
        .launch(())
        .forward(sender.input_sender(), |message| message);
    nav.add(page.widget());
    page
}
