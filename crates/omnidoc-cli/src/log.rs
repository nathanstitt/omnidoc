//! The log of `-v`: the `tracing` events of the library at level WARN
//! (what it could not render) go to stderr.
//!
//! The text format is one line for each event, `omnidoc: <message>`. The
//! JSON format is one object for each event, with the level, the target,
//! the fields and the spans (with their fields) that the event is in.

use std::fmt;

use tracing::subscriber::DefaultGuard;
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::Layer;

/// The values of `--log-format`.
pub(crate) const FORMATS: &str = "text or json";

/// Installs the subscriber of `-v` on this thread until the guard drops;
/// `None` without `-v`. The worker threads of the library carry it.
pub(crate) fn install(verbose: bool, format: &str) -> Result<Option<DefaultGuard>, String> {
    let json = match format {
        "text" => false,
        "json" => true,
        other => {
            return Err(format!(
                "unsupported --log-format {} (want {FORMATS})",
                omnidoc_gostd::quote(other)
            ))
        }
    };
    if !verbose {
        return Ok(None);
    }
    // The spans pass the filter, so that an event has their fields.
    let filter = filter_fn(|meta: &Metadata<'_>| meta.is_span() || *meta.level() <= Level::WARN);
    let layer = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    let subscriber = tracing_subscriber::registry();
    let guard = if json {
        let layer = layer
            .json()
            .with_current_span(true)
            .with_span_list(true)
            .with_filter(filter);
        tracing::subscriber::set_default(subscriber.with(layer))
    } else {
        let layer = layer.event_format(MessageOnly).with_filter(filter);
        tracing::subscriber::set_default(subscriber.with(layer))
    };
    Ok(Some(guard))
}

/// `omnidoc: <message>`: the line that the library logged before it used
/// `tracing`.
struct MessageOnly;

impl<S, N> FormatEvent<S, N> for MessageOnly
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        writer.write_str("omnidoc: ")?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}
