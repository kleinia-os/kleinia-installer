#![warn(rust_2018_idioms)]
mod app;
mod brand;
#[cfg_attr(feature = "demo", allow(dead_code))]
mod cfg;
mod pages;
mod prelude;
mod state;
mod step;
mod system;

use parking_lot::RwLock;
use std::{
    path::PathBuf,
    sync::{LazyLock, OnceLock},
};

use crate::{prelude::*, state::APPLICATION_STATE};
use app::{AppModel, AppMsg, Page};
use i18n_embed::LanguageLoader as _;
use relm4::SharedState;
use tracing_subscriber::{EnvFilter, fmt, prelude::*};

/// State related to the user's installation configuration
static CONFIG: SharedState<cfg::ReadymadeConfig> = SharedState::new();

/// The log of this run, once logging has been set up.
static LOG_FILE: OnceLock<PathBuf> = OnceLock::new();

pub static LL: LazyLock<RwLock<i18n_embed::fluent::FluentLanguageLoader>> =
    LazyLock::new(|| RwLock::new(handle_l10n()));

#[derive(rust_embed::RustEmbed)]
#[folder = "po/"]
struct Localizations;

static LOCALE_SOLVER: LazyLock<poly_l10n::LocaleFallbackSolver> = LazyLock::new(Default::default);

const APPID: &str = "com.fyralabs.Readymade";

static AVAILABLE_LANGS: LazyLock<Vec<i18n_embed::unic_langid::LanguageIdentifier>> =
    LazyLock::new(|| {
        let loader = i18n_embed::fluent::fluent_language_loader!();
        let langs: Vec<_> = loader.available_languages(&Localizations).unwrap();
        for l in &langs {
            tracing::warn!("[LANG] {}", l);
        }
        langs
    });

fn handle_l10n() -> i18n_embed::fluent::FluentLanguageLoader {
    use i18n_embed::LanguageLoader;
    let loader = i18n_embed::fluent::fluent_language_loader!();
    let mut langs = poly_l10n::system_want_langids()
        .flat_map(|li| LOCALE_SOLVER.solve_locale(li))
        .filter(|li| AVAILABLE_LANGS.contains(li))
        .collect_vec();
    if langs.is_empty() {
        langs = vec![loader.fallback_language().clone()];
    }
    loader.load_languages(&Localizations, &langs).unwrap();
    loader
}

#[allow(clippy::missing_errors_doc)]
#[allow(clippy::missing_panics_doc)]
fn main() -> Result<()> {
    #[cfg(not(feature = "demo"))]
    let _guard = sentry::init((
        "https://d5f6d7f57fee8ac5deac757e05d1b0bd@o271654.ingest.us.sentry.io/4510871707713536",
        sentry::ClientOptions {
            release: sentry::release_name!(),
            send_default_pii: false,
            auto_session_tracking: true,
            session_mode: sentry::SessionMode::Application,
            enable_logs: true,
            ..Default::default()
        },
    ));
    // PERF: this is probably premature optimisation but hey it kinda helps
    let langs_th = std::thread::spawn(|| LazyLock::force(&AVAILABLE_LANGS));
    let _guard = setup_hooks();

    #[cfg(not(feature = "demo"))]
    if let Some((i, _)) = std::env::args().find_position(|arg| arg == "--non-interactive") {
        langs_th.join().expect("cannot join available_langs_th");
        return play_from_stdin(std::env::args().nth(i.wrapping_add(1)));
    }

    *CONFIG.write() = cfg::get_cfg()?;

    gtk::gio::resources_register_include!("resources.gresource")?;

    // Load external gresource files for downstream overrides
    // #78
    let gresources = std::fs::read_dir("/usr/share/readymade/resources");
    _ = gresources.into_iter().flatten().try_for_each(|f| {
        let file = f?;
        if file.file_name().as_encoded_bytes().ends_with(b"gresource") {
            gtk::gio::resources_register(&gtk::gio::Resource::load(file.path())?);
        }
        Result::<()>::Ok(())
    });

    // style.css and the icons are picked up from the resource path that matches the ID
    let app = adw::Application::builder().application_id(APPID).build();

    tracing::debug!("Starting Readymade");
    *LL.write() = handle_l10n();
    langs_th.join().expect("cannot join available_langs_th");
    RelmApp::from_app(app).run::<AppModel>(());
    Ok(())
}

/// Run the playbook given on stdin, and report the progress to the IPC channel if there is one.
#[cfg(not(feature = "demo"))]
fn play_from_stdin(channel_id: Option<String>) -> Result<()> {
    use libreadymade::playbook::Playbook;

    tracing::info!("Running in non-interactive mode");
    let playbook: Playbook =
        serde_json::from_reader(std::io::stdin()).wrap_err("cannot read the playbook")?;

    let (progress, receiver) = Playbook::channel();
    let forwarder = if let Some(channel_id) = channel_id {
        let sender = ipc_channel::ipc::IpcSender::connect(channel_id)?;
        Some(std::thread::spawn(move || {
            if let Err(err) = receiver.into_iter().try_for_each(|msg| sender.send(msg)) {
                tracing::error!("Failed to send progress to parent process: {err:?}");
            }
        }))
    } else {
        None
    };

    let result = playbook
        .play(progress)
        .inspect_err(|e| _ = sentry_eyre::capture_report(e));
    // the parent needs every message to tell how far a failed installation got
    if forwarder.is_some_and(|thread| thread.join().is_err()) {
        tracing::error!("The progress reporting thread panicked");
    }
    result
}

/// Returns a logging guard.
///
/// # Panics
/// - cannot install `color_eyre`
/// - cannot create readymade tempdir
#[allow(clippy::cognitive_complexity)]
fn setup_hooks() -> impl std::any::Any {
    for arg in std::env::args() {
        if arg.starts_with("READYMADE_")
            || arg.starts_with("REPART_COPY_SOURCE")
            || arg.starts_with("NO_COLOR")
        {
            let (key, value) = arg.split_once('=').unwrap();
            println!("Setting env var {key} to {value}");
            unsafe { std::env::set_var(key, value) };
        }
    }

    let is_non_interactive = std::env::args().any(|arg| arg == "--non-interactive");

    let readymade_log_file = if is_non_interactive {
        "readymade-non-interactive.log"
    } else {
        "readymade.log"
    };

    color_eyre::install().expect("install color_eyre");
    let temp_dir = tempfile::Builder::new()
        .prefix("readymade-logs")
        .tempdir()
        .expect("create readymade logs tempdir")
        .keep();
    // create dir
    std::fs::create_dir_all(&temp_dir).expect("create readymade logs tempdir");
    LOG_FILE
        .set(temp_dir.join(readymade_log_file))
        .expect("logging is set up once");
    let file_appender = tracing_appender::rolling::never(&temp_dir, readymade_log_file);
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    tracing_subscriber::registry()
        .with(fmt::layer().pretty().with_ansi(!no_color::is_no_color()))
        .with(sentry::integrations::tracing::layer())
        .with(EnvFilter::from_env("READYMADE_LOG"))
        .with(
            tracing_journald::layer()
                .unwrap()
                .with_syslog_identifier("readymade".to_owned()),
        )
        .with(
            fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false)
                .compact(),
        )
        .init();

    if cfg!(debug_assertions) {
        tracing::info!("Running in debug mode");
    }
    tracing::info!(
        "Readymade Installer {version}",
        version = env!("CARGO_PKG_VERSION")
    );
    tracing::info!("Logging to journald");
    tracing::info!(
        "Logging to {tmp}/readymade.log",
        tmp = temp_dir.to_string_lossy()
    );
    guard
}
