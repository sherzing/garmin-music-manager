//! `wristband`: the desktop app. The core (the library crate) with a window
//! of the system's web view on its page. Behaviour lives in the core
//! (`garmin_music_manager::desktop`); this program opens the window, asks
//! before quitting while a job runs, and passes on what the core tells it.

#[cfg(target_os = "macos")]
mod menu;
mod self_check;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use garmin_music_manager::desktop::{
    self, ChooseFolder, Desktop, MayQuit, Opened, Options, Standby,
};
use garmin_music_manager::stderr_line;
use garmin_music_manager::watch::Watch;
use garmin_music_manager::watch::mtp::MtpWatch;
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{WebView, WebViewBuilder};

/// The app's name, as the window and the system show it.
pub(crate) const NAME: &str = "Wristband";

const USAGE: &str = "\
Usage: wristband [--self-check]

Opens Wristband: music, podcasts and audiobooks for Garmin watches.

  --self-check   open the window against a simulated watch and a small
                 library made for the check, print what the page shows as
                 JSON, and exit: 0 when the page came up, 1 when not
  --version      print the version
  --help         print this";

/// The version, with the commit a release build was made from
/// (packaging/build-release.sh sets WRISTBAND_COMMIT).
pub(crate) fn version() -> String {
    match option_env!("WRISTBAND_COMMIT") {
        Some(commit) => format!("{} (commit {commit})", env!("CARGO_PKG_VERSION")),
        None => env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// What reaches the window from outside the event loop.
pub(crate) enum Outside {
    /// What the self-check's question to the page came back with.
    Seen(String),
    /// The core has something to say.
    Core(desktop::Event),
    /// "Quit" was picked in the menu.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    QuitAsked,
    /// "Choose" was pressed on the page: open the system's folder dialog on
    /// `start` and send what was chosen, or `None`, to `reply`.
    ChooseFolder {
        start: PathBuf,
        reply: mpsc::Sender<Option<PathBuf>>,
    },
}

/// What the window shows, kept for as long as it is open.
enum Shown {
    /// This program's own core.
    Own(Box<Desktop>),
    /// The terminal version that already ran; the standby keeps a second
    /// start from opening a second window.
    Terminal(#[allow(dead_code)] Standby),
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let self_check = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--self-check"] => true,
        ["--version"] => {
            println!("wristband {}", version());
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

    // The event loop comes first: the core tells the window things through it.
    let event_loop: EventLoop<Outside> = EventLoopBuilder::with_user_event().build();
    let to_the_window = Mutex::new(event_loop.create_proxy());
    let on_event = move |event: desktop::Event| {
        let _ = to_the_window
            .lock()
            .unwrap()
            .send_event(Outside::Core(event));
    };

    let opened = match &scratch {
        Some(scratch) => open_for_the_check(scratch, on_event),
        None => match garmin_music_manager::config::default_path() {
            Some(config) => desktop::open(
                &config,
                || Box::new(MtpWatch::new()) as Box<dyn Watch>,
                Options {
                    choose_folder: Some(folder_dialog(event_loop.create_proxy())),
                    ..Options::default()
                },
                on_event,
            ),
            None => Err("no home folder is set, so there is no place for the config".to_string()),
        },
    };
    // Dialogs are for a person; the self-check talks on stderr only.
    let tell = |text: &str| {
        stderr_line(&format!("wristband: {text}"));
        if !self_check {
            say(None, text);
        }
    };
    let (url, shown) = match opened {
        Ok(Opened::Started(desktop)) => (desktop.url(), Shown::Own(desktop)),
        Ok(Opened::Attached { url, standby }) => (url, Shown::Terminal(standby)),
        Ok(Opened::AlreadyOpen) => return ExitCode::SUCCESS,
        Ok(Opened::TerminalOnNetwork { url }) => {
            tell(&format!(
                "The terminal version (gmm serve) is already running on this computer and \
                 answers on the network at {url}. Open that address in a browser, or stop \
                 it and open {NAME} again."
            ));
            return ExitCode::SUCCESS;
        }
        Err(reason) => {
            tell(&format!("{NAME} cannot start: {reason}"));
            return ExitCode::FAILURE;
        }
    };
    stderr_line(&format!("wristband: the page is at {url}"));

    run_window(event_loop, url, shown, scratch)
}

/// The page's "Choose" as the core calls it, on a thread of its own: the
/// dialog has to open on the window's thread, so the request goes there and
/// this waits for the answer.
fn folder_dialog(to_the_window: EventLoopProxy<Outside>) -> ChooseFolder {
    let to_the_window = Mutex::new(to_the_window);
    Arc::new(move |start: &Path| {
        let (reply, chosen) = mpsc::channel();
        let asked = to_the_window
            .lock()
            .unwrap()
            .send_event(Outside::ChooseFolder {
                start: start.to_path_buf(),
                reply,
            });
        // No window any more, or it closed while the dialog was open: nothing chosen.
        asked.ok()?;
        chosen.recv().ok().flatten()
    })
}

/// Starts the core for the self-check: the scratch config, a simulated
/// watch, any free port.
fn open_for_the_check(
    scratch: &self_check::Scratch,
    on_event: impl Fn(desktop::Event) + Send + Sync + 'static,
) -> Result<Opened, String> {
    let watch = scratch
        .watch()
        .map_err(|error| format!("cannot keep a simulated watch: {error}"))?;
    let options = Options {
        port: 0,
        places: scratch.places(),
        ..Options::default()
    };
    desktop::open(
        &scratch.config(),
        move || Box::new(watch.clone()) as Box<dyn Watch>,
        options,
        on_event,
    )
}

/// Opens the window on `url` and runs until it is closed. With `scratch`
/// (the self-check) it asks the page what it shows instead, prints that and
/// ends the program.
fn run_window(
    event_loop: EventLoop<Outside>,
    url: String,
    shown: Shown,
    scratch: Option<self_check::Scratch>,
) -> ExitCode {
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

    #[cfg(target_os = "macos")]
    menu::install(&proxy);

    let mut check = scratch.map(self_check::Check::new);
    let mut shown = Some(shown);
    event_loop.run(move |event, _, control_flow| {
        // Kept until the program ends: the window and its web view.
        let _keep = (&window, &web_view);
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
                    if matches!(control_flow, ControlFlow::ExitWithCode(_)) {
                        end(&mut shown, &window);
                    }
                }
            }
            Event::UserEvent(Outside::Seen(answer)) => {
                if let Some(check) = &mut check
                    && let Some(seen) = check.answer(&answer, &window.title())
                {
                    println!("{seen}");
                    check.tidy();
                    end(&mut shown, &window);
                    *control_flow = ControlFlow::ExitWithCode(0);
                }
            }
            Event::UserEvent(Outside::Core(desktop::Event::ToTheFront)) => {
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(Outside::ChooseFolder { start, reply }) => {
                let chosen = rfd::FileDialog::new()
                    .set_title("Choose a folder")
                    .set_directory(&start)
                    .set_parent(&window)
                    .pick_folder();
                let _ = reply.send(chosen);
            }
            // The self-check has nobody to ask.
            Event::UserEvent(Outside::QuitAsked)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } if check.is_some() || may_quit(&shown, &window) => {
                if let Some(check) = &mut check {
                    check.tidy();
                }
                end(&mut shown, &window);
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    })
}

/// Whether the app may quit now. While a copy or a removal runs, the user
/// is asked first (spec WA5).
fn may_quit(shown: &Option<Shown>, window: &Window) -> bool {
    match shown {
        Some(Shown::Own(desktop)) => match desktop.may_quit() {
            MayQuit::Yes => true,
            MayQuit::Ask(question) => confirm(window, &question),
        },
        _ => true,
    }
}

/// Ends what the window showed. The app's own core stops a running job and
/// lets go of the watch before this returns (spec WA5, WA6); that can take
/// a few seconds, so the window goes away first. A terminal version the
/// window showed runs on.
fn end(shown: &mut Option<Shown>, window: &Window) {
    window.set_visible(false);
    if let Some(Shown::Own(desktop)) = shown.take() {
        desktop.quit();
    }
}

/// Asks `question` with the buttons "Quit" and "Keep running".
fn confirm(window: &Window, question: &str) -> bool {
    const QUIT: &str = "Quit";
    let answer = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(NAME)
        .set_description(question)
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            QUIT.to_string(),
            "Keep running".to_string(),
        ))
        .set_parent(window)
        .show();
    match answer {
        rfd::MessageDialogResult::Ok | rfd::MessageDialogResult::Yes => true,
        rfd::MessageDialogResult::Custom(picked) => picked == QUIT,
        _ => false,
    }
}

/// Tells the user `text` in a dialog with one button.
fn say(window: Option<&Window>, text: &str) {
    let dialog = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(NAME)
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok);
    match window {
        Some(window) => dialog.set_parent(window).show(),
        None => dialog.show(),
    };
}

/// One round of the self-check: gives up when the time is over, else asks
/// the page again and comes back after a moment.
fn ask_the_page(
    check: &mut self_check::Check,
    web_view: &WebView,
    proxy: &EventLoopProxy<Outside>,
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
            let _ = proxy.send_event(Outside::Seen(answer));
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
