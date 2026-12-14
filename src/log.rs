//! The app's log: where its lines about the watch and about copies go. By
//! default each line goes to stderr; a test can start the app with a log
//! that collects the lines instead.

use std::sync::{Arc, Mutex};

/// Where log lines go. Clones write to the same place.
#[derive(Clone, Debug, Default)]
pub struct Log {
    /// The lines kept, when the log collects them; `None` for stderr.
    collected: Option<Arc<Mutex<Vec<String>>>>,
}

impl Log {
    /// Writes each line to stderr.
    pub fn stderr() -> Log {
        Log::default()
    }

    /// Keeps each line, for [`Log::lines`].
    pub fn collecting() -> Log {
        Log {
            collected: Some(Arc::default()),
        }
    }

    /// Writes one line, such as `gmm: no watch found`.
    pub fn line(&self, line: impl Into<String>) {
        let line = line.into();
        match &self.collected {
            Some(lines) => lines.lock().unwrap().push(line),
            None => eprintln!("{line}"),
        }
    }

    /// The lines collected so far, in order; none for a log to stderr.
    pub fn lines(&self) -> Vec<String> {
        self.collected
            .as_ref()
            .map(|lines| lines.lock().unwrap().clone())
            .unwrap_or_default()
    }
}
