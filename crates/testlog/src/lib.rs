//! Test support: the messages of the `tracing` events that a closure
//! emits, on its own thread and on the worker threads that carry its
//! context (`omnidoc_render::TraceContext`).
//!
//! The subscriber is thread-scoped, so tests that run in parallel do not
//! see the events of each other.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use tracing::field::{Field, Visit};
use tracing::Event;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

struct Capture(Arc<Mutex<Vec<String>>>);

struct Message<'a>(&'a mut String);

impl Visit for Message<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        }
    }
}

impl<S: tracing::Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut line = String::new();
        event.record(&mut Message(&mut line));
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(line);
    }
}

/// A scoped dispatcher that lives as long as the process and is
/// interested in nothing. When a process has one scoped dispatcher only,
/// `tracing` takes the default of the current thread for the interest of a
/// callsite that it registers: a thread with no subscriber that hits a
/// callsite first makes the callsite "never", and a capture on another
/// thread loses its events. With two, the interest of a callsite comes
/// from each live dispatcher ("sometimes"), and each event asks the
/// dispatcher of its own thread.
fn second_dispatcher() {
    static NONE: OnceLock<tracing::Dispatch> = OnceLock::new();
    NONE.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
}

/// Runs `f`; its result and the message of each event, in order.
pub fn messages<R>(f: impl FnOnce() -> R) -> (R, Vec<String>) {
    second_dispatcher();
    let log = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Capture(log.clone()));
    let r = tracing::subscriber::with_default(subscriber, f);
    let log = std::mem::take(&mut *log.lock().unwrap_or_else(|e| e.into_inner()));
    (r, log)
}

/// Runs `f`; its result and the message of each event, each followed by
/// `"\n"`.
pub fn capture<R>(f: impl FnOnce() -> R) -> (R, String) {
    let (r, log) = messages(f);
    (r, log.iter().map(|m| format!("{m}\n")).collect())
}

/// Runs `f`; the messages of its events, one per item.
pub fn lines(f: impl FnOnce()) -> Vec<String> {
    messages(f).1
}
