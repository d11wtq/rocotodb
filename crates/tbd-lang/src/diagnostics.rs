//! Rendering errors against source text.

use ariadne::{Config, Label, Report, ReportKind, Source};
use tbd_core::Span;

/// Renders an error message pointing at `span` in `source`, as plain text.
///
/// Used for parse errors, type errors and runtime errors alike, so every
/// error a user sees has the same shape regardless of which layer raised it.
pub fn render(source: &str, span: Span, message: &str) -> String {
    let id = "input";
    let end = span.end.min(source.len());
    let start = span.start.min(end);
    let mut buf = Vec::new();
    let report = Report::build(ReportKind::Error, (id, start..end))
        .with_config(Config::default().with_color(false))
        .with_message(message)
        .with_label(Label::new((id, start..end)).with_message(message))
        .finish();
    if report.write((id, Source::from(source)), &mut buf).is_err() {
        return format!("error: {message}");
    }
    String::from_utf8_lossy(&buf).into_owned()
}
