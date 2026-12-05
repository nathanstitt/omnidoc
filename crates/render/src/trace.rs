//! The `tracing` context of a caller, carried into worker threads.

use tracing::{Dispatch, Span};

/// The dispatcher and the span of the thread that captures it.
///
/// A new thread starts with the global dispatcher and no span. A caller
/// that sets a scoped subscriber (`tracing::subscriber::with_default`) or
/// opens a span for a request does not see the events of the worker
/// threads of omnidoc, unless each worker runs in the context of the
/// caller. Capture it on the calling thread before the workers start, and
/// run the body of each worker with [`TraceContext::run`].
#[derive(Clone)]
pub struct TraceContext {
    dispatch: Dispatch,
    span: Span,
}

impl TraceContext {
    /// The dispatcher and the current span of this thread.
    pub fn capture() -> TraceContext {
        TraceContext {
            dispatch: tracing::dispatcher::get_default(|d| d.clone()),
            span: Span::current(),
        }
    }

    /// Runs `f` with the captured dispatcher as the default and in the
    /// captured span.
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        tracing::dispatcher::with_default(&self.dispatch, || self.span.in_scope(f))
    }
}
