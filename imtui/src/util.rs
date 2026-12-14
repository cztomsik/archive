//! Small text helpers.

/// Hard-wrap `text` at `max_width` display columns (1 codepoint = 1 column).
///
/// Wraps mid-word when a word is too long, honors explicit newlines, and
/// skips exactly one leading whitespace character at each wrap boundary
/// (additional whitespace is preserved for the next line).
pub fn word_wrap(text: &str, max_width: usize) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut col = 0usize;
    let mut start = 0usize; // byte offset where the current line begins

    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        col += 1;

        if c == '\n' {
            lines.push(&text[start..i]);
            col = 0;
            start = i + 1; // '\n' is one byte
            continue;
        }

        if col == max_width {
            lines.push(&text[start..i + c.len_utf8()]);
            col = 0;
            // Skip only the first whitespace character at the boundary to
            // preserve additional whitespace for the next line.
            match chars.peek().copied() {
                Some((j, nc)) if nc.is_ascii_whitespace() => {
                    chars.next();
                    start = j + nc.len_utf8();
                }
                _ => {
                    start = i + c.len_utf8();
                }
            }
        }
    }

    if start < text.len() {
        lines.push(&text[start..]);
    }

    lines
}

/// Number of lines `text` occupies when wrapped at `max_width`.
pub fn count_lines(text: &str, max_width: usize) -> usize {
    word_wrap(text, max_width).len()
}
