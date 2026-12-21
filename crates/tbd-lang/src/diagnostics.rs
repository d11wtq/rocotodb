//! Rendering errors against source text.

use ariadne::{Config, IndexType, Label, Report, ReportKind, Source};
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
        // Spans are byte offsets; ariadne defaults to char offsets.
        .with_config(
            Config::default()
                .with_color(false)
                .with_index_type(IndexType::Byte),
        )
        .with_message(message)
        .with_label(Label::new((id, start..end)).with_message(message))
        .finish();
    if report.write((id, Source::from(source)), &mut buf).is_err() {
        return format!("error: {message}");
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_after_multibyte_characters() {
        let src = "// é\nUsers JOIN WHERE x";
        let start = src.find("WHERE").unwrap();
        let out = render(src, Span::new(start, start + 5), "boom");
        // The label sits under `WHERE`, which starts at column 12.
        assert!(out.contains("2:12"), "{out}");
    }
}
