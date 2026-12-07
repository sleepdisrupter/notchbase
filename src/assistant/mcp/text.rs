//! Plain text from a model: no control characters, no characters that reorder or hide text, and a hard length cap.

/// Characters that never show but change how text looks: bidi controls, zero-width marks and the byte order mark.
fn hidden(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}'
        | '\u{061C}' | '\u{FEFF}')
}

fn clip(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(cap.saturating_sub(1)).collect();
    clipped.truncate(clipped.trim_end().len());
    clipped.push('…');
    clipped
}

/// One line: every control character and line break becomes a space, runs of spaces collapse, and it is cut to `cap`.
pub(super) fn line(text: &str, cap: usize) -> String {
    let spaced: String = text
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| if c.is_whitespace() || c.is_control() { ' ' } else { c })
        .collect();
    clip(&spaced.split_whitespace().collect::<Vec<_>>().join(" "), cap)
}

/// A few lines: line breaks stay (at most one blank line in a row), other controls become spaces.
pub(super) fn block(text: &str, cap: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let one = line(raw, usize::MAX);
        if one.is_empty() && lines.last().is_none_or(String::is_empty) {
            continue;
        }
        lines.push(one);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    clip(&lines.join("\n"), cap)
}

/// A live activity id: letters, digits and `. _ : / -`, 1 to `cap` characters. Anything else is refused, not repaired.
pub(super) fn id(text: &str, cap: usize) -> Option<String> {
    let text = text.trim();
    let fine = !text.is_empty()
        && text.chars().count() <= cap
        && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '-'));
    fine.then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_flattens_breaks_and_controls() {
        assert_eq!(line("  build\n  done\t\u{7}ok  ", 80), "build done ok");
        assert_eq!(line("a\u{2028}b", 80), "a b");
    }

    #[test]
    fn line_drops_text_that_reorders_or_hides() {
        assert_eq!(line("pay\u{202E}live\u{202C} now\u{200B}!", 80), "paylive now!");
        assert_eq!(line("\u{FEFF}hello", 80), "hello");
    }

    #[test]
    fn cut_keeps_the_cap_with_an_ellipsis() {
        let cut = line(&"x".repeat(200), 80);
        assert_eq!(cut.chars().count(), 80);
        assert!(cut.ends_with('…'));
        assert_eq!(line("short", 80), "short");
        assert_eq!(line("héllo wörld", 6), "héllo…");
    }

    #[test]
    fn block_keeps_a_few_lines() {
        assert_eq!(block("one\r\ntwo\n\n\n\nthree\n\n", 240), "one\ntwo\n\nthree");
        assert_eq!(block("\n\n", 240), "");
        assert_eq!(block("a\u{0}b", 240), "a b");
    }

    #[test]
    fn id_is_checked_not_repaired() {
        assert_eq!(id(" build-1.a:b/c_d ", 64).as_deref(), Some("build-1.a:b/c_d"));
        assert_eq!(id("", 64), None);
        assert_eq!(id("has space", 64), None);
        assert_eq!(id("é", 64), None);
        assert_eq!(id(&"a".repeat(65), 64), None);
    }
}
