//! `wristband`: the desktop app. The core (the library crate) with a window
//! of the system's web view on its page. Behaviour lives in the core; this
//! program opens the window.

mod self_check;

use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use garmin_music_manager::watch::Watch;
use garmin_music_manager::watch::mtp::MtpWatch;
use garmin_music_manager::{App, Places, stderr_line};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{WebView, WebViewBuilder};

/// The app's name, as the window and the system show it.
const NAME: &str = "Wristband";

const USAGE: &str = "\
Usage: wristband [--self-check]

Opens Wristband: music, podcasts and audiobooks for Garmin watches.

  --self-check   open the window against a simulated watch and a small
                 library made for the check, print what the page shows as
                 JSON, and exit: 0 when the page came up, 1 when not
  --version      print the version
  --help         print this";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let self_check = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--self-check"] => true,
        ["--version"] => {
            println!("wristband {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["--help"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            stderr_line(&format!("wristband: unknown arguments.\n{USAGE}"));
            return ExitCode::FAILURE;
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            stderr_line(&format!("wristband: cannot start: {error}"));
            return ExitCode::FAILURE;
        }
    };

    let scratch = if self_check {
        match self_check::Scratch::make() {
            Ok(scratch) => Some(scratch),
            Err(error) => {
                stderr_line(&format!(
                    "wristband: cannot make the folders for the self-check: {error}"
                ));
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let started = match &scratch {
        Some(scratch) => scratch
            .watch()
            .map_err(|error| format!("cannot keep a simulated watch: {error}"))
            .and_then(|watch| start_core(&runtime, &scratch.config(), watch, scratch.places())),
        None => match garmin_music_manager::config::default_path() {
            Some(config) => start_core(
                &runtime,
                &config,
                MtpWatch::new(),
                Places::from_environment(),
            ),
            None => Err("no home folder is set, so there is no place for the config".to_string()),
        },
    };
    let address = match started {
        Ok(address) => address,
        Err(reason) => {
            stderr_line(&format!("wristband: {reason}"));
            return ExitCode::FAILURE;
        }
    };

    // The web view is given the name, not the number: macOS lets an app reach
    // `localhost` in the clear, an IP address not without more (research.md 1).
    let url = if address.ip().is_loopback() {
        format!("http://localhost:{}/", address.port())
    } else {
        format!("http://{address}/")
    };
    stderr_line(&format!("wristband: the page is at {url}"));

    run_window(url, scratch, runtime)
}

/// Starts the core and its server; gives the address it listens on.
fn start_core(
    runtime: &tokio::runtime::Runtime,
    config: &Path,
    watch: impl Watch,
    places: Places,
) -> Result<SocketAddr, String> {
    runtime.block_on(async {
        let app = App::with_places(config, watch, places).map_err(|error| error.to_string())?;
        if let Some(note) = app.config_note() {
            stderr_line(&format!("wristband: {note}"));
        }
        let server = app
            .bind()
            .await
            .map_err(|error| format!("cannot listen on {}: {error}", app.listen_address()))?;
        let address = server.local_address();
        tokio::spawn(async move {
            // The app lives as long as its server.
            let _app = app;
            if let Err(error) = server.run().await {
                stderr_line(&format!("wristband: the server stopped: {error}"));
            }
        });
        Ok(address)
    })
}

enum FromThePage {
    /// What the self-check's question to the page came back with.
    Seen(String),
}

/// Opens the window on `url` and runs until it is closed. With `scratch`
/// (the self-check) it asks the page what it shows instead, prints that and
/// ends the program.
fn run_window(
    url: String,
    scratch: Option<self_check::Scratch>,
    runtime: tokio::runtime::Runtime,
) -> ExitCode {
    let event_loop: EventLoop<FromThePage> = EventLoopBuilder::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = match WindowBuilder::new()
        .with_title(NAME)
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .build(&event_loop)
    {
        Ok(window) => window,
        Err(error) => {
            stderr_line(&format!("wristband: cannot open a window: {error}"));
            return ExitCode::FAILURE;
        }
    };
    let web_view = match web_view(&window, &url) {
        Ok(web_view) => web_view,
        Err(error) => {
            stderr_line(&format!(
                "wristband: cannot open the system's web view: {error}"
            ));
            return ExitCode::FAILURE;
        }
    };

    let mut check = scratch.map(self_check::Check::new);
    event_loop.run(move |event, _, control_flow| {
        // Kept until the program ends: the window, its web view, and the
        // runtime the core runs on.
        let _keep = (&window, &web_view, &runtime);
        match event {
            Event::NewEvents(StartCause::Init) => {
                *control_flow = match &check {
                    Some(_) => ControlFlow::WaitUntil(Instant::now() + self_check::EVERY),
                    None => ControlFlow::Wait,
                };
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if let Some(check) = &mut check {
                    *control_flow = ask_the_page(check, &web_view, &proxy);
                }
            }
            Event::UserEvent(FromThePage::Seen(answer)) => {
                if let Some(check) = &mut check
                    && let Some(seen) = check.answer(&answer)
                {
                    println!("{seen}");
                    check.tidy();
                    *control_flow = ControlFlow::ExitWithCode(0);
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(check) = &mut check {
                    check.tidy();
                }
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}

/// One round of the self-check: gives up when the time is over, else asks
/// the page again and comes back after a moment.
fn ask_the_page(
    check: &mut self_check::Check,
    web_view: &WebView,
    proxy: &EventLoopProxy<FromThePage>,
) -> ControlFlow {
    if check.time_is_over() {
        stderr_line(&format!(
            "wristband: self-check failed: {}",
            check.why_it_failed()
        ));
        check.tidy();
        return ControlFlow::ExitWithCode(1);
    }
    let proxy = proxy.clone();
    if let Err(error) =
        web_view.evaluate_script_with_callback(self_check::QUESTION, move |answer| {
            let _ = proxy.send_event(FromThePage::Seen(answer));
        })
    {
        check.note(format!("the page could not be asked: {error}"));
    }
    ControlFlow::WaitUntil(Instant::now() + self_check::EVERY)
}

#[cfg(not(target_os = "linux"))]
fn web_view(window: &Window, url: &str) -> wry::Result<WebView> {
    WebViewBuilder::new().with_url(url).build(window)
}

#[cfg(target_os = "linux")]
fn web_view(window: &Window, url: &str) -> wry::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    // On Linux the web view goes into the window's GTK box.
    let Some(vbox) = window.default_vbox() else {
        return Err(wry::Error::MessageSender);
    };
    WebViewBuilder::new().with_url(url).build_gtk(vbox)
}

/// How long the self-check waits for the page.
pub(crate) const PATIENCE: Duration = Duration::from_secs(30);
