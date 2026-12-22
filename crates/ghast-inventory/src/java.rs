//! Java's own rules for blank text, where Rust's `char::is_whitespace` differs from them.

/// `Character.isWhitespace` (Java 8, which the versions up to 1.16.5 run on): no no-break
/// spaces and no U+0085, but the separators U+001C to U+001F and the former space U+180E.
fn is_whitespace(c: char) -> bool {
    match c {
        '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{85}' => false,
        '\u{1c}'..='\u{1f}' | '\u{180e}' => true,
        c => c.is_whitespace(),
    }
}

/// `StringUtils.isBlank` of commons-lang3 (the anvil up to 1.16.5).
pub(crate) fn is_blank(s: &str) -> bool {
    s.chars().all(is_whitespace)
}

/// `StringUtil.isBlank` of 26.x: Java 25's `Character.isWhitespace` or `isSpaceChar`, so the
/// no-break spaces count as well (and U+180E no longer does).
#[cfg(modern)]
pub(crate) fn is_blank_26(s: &str) -> bool {
    s.chars()
        .all(|c| matches!(c, '\u{1c}'..='\u{1f}') || (c != '\u{85}' && c.is_whitespace()))
}
