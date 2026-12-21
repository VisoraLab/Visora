//! Reads the text of ASS events.
//!
//! FFmpeg turns every text format into these. Only line breaks, bold and
//! italic are kept: positions, fonts and effects are ignored.

use super::{Text, TextStyle};

/// Fields before the text: ReadOrder, Layer, Style, Name, MarginL, MarginR,
/// MarginV, Effect.
const FIELDS_BEFORE_TEXT: usize = 8;

/// The text of an event. `None` if there is nothing to read.
pub(super) fn parse(event: &str) -> Option<Text> {
    let source = event.splitn(FIELDS_BEFORE_TEXT + 1, ',').last()?;
    let mut out = Text::default();
    let mut style = TextStyle::default();
    let mut drawing = false;
    let mut rest = source.trim_end();
    while let Some(c) = rest.chars().next() {
        // `{\i1}`: a block of tags.
        if c == '{'
            && let Some(end) = rest.find('}')
        {
            for tag in rest[1..end].split('\\').skip(1) {
                apply(tag.trim(), &mut style, &mut drawing);
            }
            rest = &rest[end + 1..];
            continue;
        }
        let (text, len) = match rest.as_bytes() {
            [b'\\', b'N', ..] => ("\n", 2),
            [b'\\', b'n', ..] => (" ", 2),
            [b'\\', b'h', ..] => ("\u{a0}", 2),
            _ => (&rest[..c.len_utf8()], c.len_utf8()),
        };
        rest = &rest[len..];
        // Outlines of shapes, written as numbers.
        if drawing || text == "\r" || (out.text.is_empty() && text.trim().is_empty()) {
            continue;
        }
        let start = out.text.len();
        out.text.push_str(text);
        if style != TextStyle::default() {
            match out.styles.last_mut() {
                Some((range, last)) if *last == style && range.end == start => {
                    range.end = out.text.len();
                }
                _ => out.styles.push((start..out.text.len(), style)),
            }
        }
    }
    let len = out.text.trim_end().len();
    out.text.truncate(len);
    out.styles.retain_mut(|(range, _)| {
        range.end = range.end.min(len);
        range.start < range.end
    });
    (len > 0).then_some(out)
}

fn apply(tag: &str, style: &mut TextStyle, drawing: &mut bool) {
    // `i1`, but not `iclip(…)`.
    let number = |name: &str| tag.strip_prefix(name)?.parse::<u32>().ok();
    if let Some(italic) = number("i") {
        style.italic = italic != 0;
    } else if let Some(bold) = number("b") {
        // 1, or a weight such as 700.
        style.bold = bold == 1 || bold >= 600;
    } else if let Some(scale) = number("p") {
        *drawing = scale != 0;
    } else if tag.starts_with('r') {
        *style = TextStyle::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITALIC: TextStyle = TextStyle {
        bold: false,
        italic: true,
    };

    fn text(source: &str) -> Text {
        parse(&format!("3,0,Default,,0,0,0,,{source}")).unwrap_or_default()
    }

    #[test]
    fn keeps_commas_and_line_breaks() {
        assert_eq!(
            text(r"Well, no.\NReally,\hno.").text,
            "Well, no.\nReally,\u{a0}no."
        );
        assert_eq!(text(" \\N ").text, "");
        assert_eq!(text("a { b").text, "a { b");
        assert_eq!(parse("not an event").unwrap().text, "not an event");
    }

    #[test]
    fn reads_styles() {
        let got = text(r"{\i1}Été{\i0} et {\b1\i1}hiver{\r}.");
        assert_eq!(got.text, "Été et hiver.");
        let both = TextStyle {
            bold: true,
            italic: true,
        };
        assert_eq!(got.styles, [(0..5, ITALIC), (9..14, both)]);
        // The space at the end goes away with its style.
        assert_eq!(text(r"{\i1}a ").styles, [(0..1, ITALIC)]);
    }

    #[test]
    fn ignores_effects_and_drawings() {
        let got = text(r"{\an8\pos(10,20)\bord2\blur1\iclip(1,2,3,4)}Top{\p1}m 0 0 l 5 5{\p0}!");
        assert_eq!(got.text, "Top!");
        assert!(got.styles.is_empty());
    }
}
