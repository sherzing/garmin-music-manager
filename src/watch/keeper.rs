//! The keeper: holds the watch on its own thread, looks for it being plugged
//! in or unplugged, and keeps what it last saw for the HTTP API. Handlers
//! never wait on the watch; they read the keeper's last view, the same way
//! they read the scanner's last scan.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};

use super::{Session, Space, Stop, Watch, WatchError, WatchFile, WatchTiming, audio_files};

/// What the keeper last saw.
#[derive(Clone, Debug)]
pub(crate) enum Seen {
    /// Not looked yet.
    Looking,
    /// No watch plugged in.
    None,
    /// Another program holds the watch.
    Held,
    /// The watch was unplugged while the app ran, and is not back.
    Unplugged,
    /// The watch stopped answering and was let go.
    NotAnswering,
    /// The watch refused to show what is on it; the app let go of it.
    Failed(String),
    PluggedIn(Arc<OnWatch>),
}

/// A plugged-in watch, as last seen.
#[derive(Debug)]
pub(crate) struct OnWatch {
    pub name: String,
    pub space: Space,
    pub files: Arc<Vec<WatchFile>>,
}

struct Shared {
    seen: Mutex<Seen>,
}

/// The handle the API holds. Dropping it ends the keeper's thread.
pub(crate) struct Keeper {
    shared: Arc<Shared>,
    simulated: bool,
    wake: Mutex<mpsc::Sender<()>>,
}

impl Keeper {
    pub fn start(watch: Box<dyn Watch>, timing: WatchTiming) -> Keeper {
        let shared = Arc::new(Shared {
            seen: Mutex::new(Seen::Looking),
        });
        let simulated = watch.is_simulated();
        let (wake, woken) = mpsc::channel();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("watch keeper".to_string())
            .spawn(move || run(thread_shared, watch, timing, woken))
            .expect("can start the watch keeper thread");
        Keeper {
            shared,
            simulated,
            wake: Mutex::new(wake),
        }
    }

    pub fn seen(&self) -> Seen {
        self.shared.seen.lock().unwrap().clone()
    }

    /// Looks for the watch again now, without waiting for the next look.
    pub fn retry(&self) {
        let _ = self.wake.lock().unwrap().send(());
    }

    pub fn is_simulated(&self) -> bool {
        self.simulated
    }
}

fn run(shared: Arc<Shared>, watch: Box<dyn Watch>, timing: WatchTiming, woken: mpsc::Receiver<()>) {
    let set = |seen: Seen| {
        let mut last = shared.seen.lock().unwrap();
        if std::mem::discriminant(&*last) != std::mem::discriminant(&seen) {
            log(&seen);
        }
        *last = seen;
    };
    // The watch while this program holds it, and how it last looked.
    let mut held: Option<(Box<dyn Session>, Arc<OnWatch>)> = None;
    let mut retried = false;
    loop {
        let looked = match held.take() {
            None => watch.open(timing.limits).and_then(|mut session| {
                let on_watch = Arc::new(look(session.as_mut())?);
                Ok((session, on_watch))
            }),
            Some((mut session, before)) => {
                let looked = if retried {
                    look(session.as_mut()).map(Arc::new)
                } else {
                    // Between Retries only the space is read: it is cheap, and
                    // it is how an unplugged watch is noticed.
                    session.space(&Stop::new()).map(|space| {
                        Arc::new(OnWatch {
                            name: before.name.clone(),
                            space,
                            files: before.files.clone(),
                        })
                    })
                };
                looked.map(|on_watch| (session, on_watch))
            }
        };
        match looked {
            Ok((session, on_watch)) => {
                set(Seen::PluggedIn(on_watch.clone()));
                held = Some((session, on_watch));
            }
            Err(WatchError::NoWatch) => {
                // Once unplugged, the watch stays "unplugged" until it is back.
                let unplugged = matches!(*shared.seen.lock().unwrap(), Seen::Unplugged);
                if !unplugged {
                    set(Seen::None);
                }
            }
            Err(error) => set(lost(error)),
        }
        retried = match woken.recv_timeout(timing.poll) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}

/// What the app shows after `error`.
fn lost(error: WatchError) -> Seen {
    match error {
        WatchError::HeldElsewhere => Seen::Held,
        WatchError::Unplugged => Seen::Unplugged,
        WatchError::NotAnswering => Seen::NotAnswering,
        WatchError::NoWatch => Seen::None,
        WatchError::Refused(_) | WatchError::Stopped => Seen::Failed(error.to_string()),
    }
}

/// Reads the watch's name, space and audio files.
fn look(session: &mut dyn Session) -> Result<OnWatch, WatchError> {
    let stop = Stop::new();
    Ok(OnWatch {
        name: session.name(),
        space: session.space(&stop)?,
        files: Arc::new(audio_files(session, &stop)?),
    })
}

/// One line on stderr when the watch's state changes. Only the watch's name
/// and counts: nothing read from the watch's identity file.
fn log(seen: &Seen) {
    match seen {
        Seen::Looking => {}
        Seen::None => eprintln!("gmm: no watch found"),
        Seen::Held => eprintln!("gmm: another program holds the watch"),
        Seen::Unplugged => eprintln!("gmm: the watch was unplugged"),
        Seen::NotAnswering => eprintln!("gmm: the watch stopped answering; let go of it"),
        Seen::Failed(why) => eprintln!("gmm: the watch: {why}"),
        Seen::PluggedIn(on_watch) => eprintln!(
            "gmm: watch plugged in: {}, {} audio files",
            on_watch.name,
            on_watch.files.len()
        ),
    }
}
