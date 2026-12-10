//! MathML for exported documents.
use quick_xml::{Reader, Writer, events::{BytesStart, Event}};

thread_local! {
    static CTX: katex::KatexContext = katex::KatexContext::default();
}

pub fn is_block(src: &str) -> bool {
    if src.contains('\n') || src.contains("\\tag") {
        return true;
    }
    let mut rest = src;
    while let Some(i) = rest.find("\\begin") {
        let after = rest[i + 6..].trim_start_matches('\n');
        if let Some(body) = after.strip_prefix('{') {
            for env in ["equation", "split", "align", "gather", "alignat", "CD"] {
                if body.strip_prefix(env).is_some_and(|r| r.starts_with('}')) {
                    return true;
                }
            }
        }
        rest = &rest[i + 6..];
    }
    false
}

/// The equation as MathML (`<math>…</math>`), for HTML export.
pub fn mathml(src: &str) -> Option<String> {
    let mut settings = katex::types::Settings::default();
    settings.display_mode = is_block(src);
    settings.output = katex::types::OutputFormat::Mathml;
    settings.throw_on_error = true;
    let expr = format!("\\displaystyle {}", src.trim());
    let markup = CTX.with(|ctx| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| katex::core::render_to_string(ctx, &expr, &settings)))
            .ok()?
            .ok()
    })?;
    Some(order_attributes(&markup).unwrap_or(markup))
}

// KaTeX stores MathML attributes in hash maps. Keep the markup stable without touching escaped values.
fn order_attributes(markup: &str) -> Option<String> {
    fn ordered(tag: BytesStart<'_>) -> Option<BytesStart<'_>> {
        let mut attrs = tag.attributes().collect::<Result<Vec<_>, _>>().ok()?;
        if attrs.len() < 2 { return Some(tag) }
        attrs.sort_unstable_by(|a, b| a.key.0.cmp(b.key.0));
        let mut sorted = tag.borrow().into_owned();
        sorted.clear_attributes().extend_attributes(attrs);
        Some(sorted)
    }

    let mut reader = Reader::from_str(markup);
    let mut writer = Writer::new(Vec::with_capacity(markup.len()));
    loop {
        let event = match reader.read_event().ok()? {
            Event::Start(tag) => Event::Start(ordered(tag)?),
            Event::Empty(tag) => Event::Empty(ordered(tag)?),
            Event::Eof => return String::from_utf8(writer.into_inner()).ok(),
            event => event,
        };
        writer.write_event(event).ok()?;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mathml_has_stable_attribute_order() {
        let formula = r"\frac{x}{y} < 2";
        let expected = super::mathml(formula).unwrap();
        assert!(expected.contains(r#"<mstyle displaystyle="true" scriptlevel="0">"#));
        assert!(expected.contains("&lt;"));
        for _ in 0..16 {
            assert_eq!(super::mathml(formula).unwrap(), expected);
        }
    }
}
