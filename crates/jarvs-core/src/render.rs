//! Text from a model or a file, made safe to print. A terminal escape or a
//! bidirectional override must never make a diff look like something else.

use similar::TextDiff;

fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}'
            | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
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

/// A complete unified diff, never shortened.
pub fn diff(path: &str, before: Option<&str>, after: &str) -> String {
    let old = before.unwrap_or("");
    let header = if before.is_some() { "modify" } else { "create" };
    let body = TextDiff::from_lines(old, after)
        .unified_diff()
        .context_radius(3)
        .header("before", "after")
        .to_string();
    safe(&format!("=== {header} {path}\n{body}"))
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
    fn long_diffs_are_complete() {
        let after = "line\n".repeat(5000) + "the end\n";
        assert!(diff("big", None, &after).contains("+the end"));
    }
}
