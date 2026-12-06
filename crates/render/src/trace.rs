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

/// Displays an error and each error of its `source()` chain, joined with
/// ": " (`a: b: c`). Use it where an error goes into a log event or into
/// another text, so that the cause is not lost.
pub struct ErrorChain<'a>(pub &'a (dyn std::error::Error + 'a));

impl std::fmt::Display for ErrorChain<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)?;
        let mut cause = self.0.source();
        while let Some(e) = cause {
            write!(f, ": {e}")?;
            cause = e.source();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::ErrorChain;

    #[derive(Debug)]
    struct Wrap(&'static str, Option<Box<Wrap>>);

    impl std::fmt::Display for Wrap {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.0)
        }
    }

    impl std::error::Error for Wrap {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.1.as_deref().map(|e| e as _)
        }
    }

    #[test]
    fn error_chain_joins_the_sources() {
        let e = Wrap(
            "a",
            Some(Box::new(Wrap("b", Some(Box::new(Wrap("c", None)))))),
        );
        assert_eq!(ErrorChain(&e).to_string(), "a: b: c");
        assert_eq!(ErrorChain(&Wrap("c", None)).to_string(), "c");
    }
}
