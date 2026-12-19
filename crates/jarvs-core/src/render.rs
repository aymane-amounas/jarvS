//! Text from a model or a file, made safe to print. A terminal escape or a
//! bidirectional override must never make a diff look like something else.

use similar::TextDiff;

/// Characters that change or vanish on screen: controls, bidirectional marks,
/// and the default-ignorable and filler code points.
pub(crate) fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}'
            | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

pub fn safe(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Text the model wrote, with every line marked so it cannot pose as part of
/// jarvS's own output.
pub fn quoted(text: &str) -> String {
    safe(text)
        .split('\n')
        .map(|line| format!("  | {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every line ends in CRLF and there is no other carriage return.
fn is_crlf(text: &str) -> bool {
    let crlf = text.matches("\r\n").count();
    crlf > 0 && crlf == text.matches('\r').count() && crlf == text.matches('\n').count()
}

/// A complete unified diff, never shortened.
pub fn diff(path: &str, before: Option<&str>, after: &str) -> String {
    let old = before.unwrap_or("");
    let crlf = is_crlf(after) && (before.is_none() || is_crlf(old));
    // Only a newline ends a line here: a lone carriage return stays visible
    // inside its line, where a language might still treat it as a break.
    let visible = |text: &str| {
        if crlf {
            text.replace("\r\n", "\n")
        } else {
            text.replace('\r', "\\u{d}")
        }
    };
    let mut header = if before.is_some() {
        format!("=== modify {path}")
    } else {
        format!("=== create {path}")
    };
    if crlf {
        header.push_str("  (CRLF line endings)");
    } else if old.contains('\r') || after.contains('\r') {
        header.push_str(
            "\nWARNING: carriage returns, shown as \\u{d}. Some tools treat one as a new line.",
        );
    }
    let body = TextDiff::from_lines(&visible(old), &visible(after))
        .unified_diff()
        .context_radius(3)
        .header("before", "after")
        .to_string();
    safe(&format!("{header}\n{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_terminal_and_bidi_tricks() {
        let shown = diff("a", Some("x\n"), "ok\u{1b}[2K\rrm\u{202e}fdp\n");
        assert!(!shown.contains(['\u{1b}', '\r', '\u{202e}']), "{shown:?}");
        assert!(shown.contains("\\u{1b}") && shown.contains("\\u{d}"));
        assert!(shown.contains("-x\n"));
    }

    #[test]
    fn invisible_characters_and_line_endings() {
        for c in [
            '\u{3164}',
            '\u{115f}',
            '\u{fe00}',
            '\u{e0100}',
            '\u{34f}',
            '\u{206a}',
        ] {
            assert!(!safe(&c.to_string()).contains(c), "{c:?}");
        }
        let lone = diff("a", Some(""), "# harmless\rimport os\n");
        assert!(lone.contains("WARNING") && lone.contains("+# harmless\\u{d}import os"));
        let crlf = diff("a", Some("x\r\ny\r\n"), "x\r\nz\r\n");
        assert!(crlf.contains("(CRLF") && !crlf.contains("\\u{d}"), "{crlf}");
        assert!(quoted("a\n=== modify x").ends_with("  | === modify x"));
    }

    #[test]
    fn long_diffs_are_complete() {
        let after = "line\n".repeat(5000) + "the end\n";
        assert!(diff("big", None, &after).contains("+the end"));
    }
}
