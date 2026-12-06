//! Cutting a document's text into passages.
//!
//! A passage is what search finds and what an agent quotes, so it should
//! hold a complete thought: paragraphs are kept together up to about
//! [`TARGET_CHARS`]; a longer paragraph is cut at a sentence end, else at a
//! space, never inside a word.

/// About how long a passage is (characters).
pub const TARGET_CHARS: usize = 1_200;
/// The longest a passage may be (characters).
pub const MAX_CHARS: usize = 1_800;

/// The passages of a text, in order. Empty text has none.
#[must_use]
pub fn chunks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut current_len = 0;
    for paragraph in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let len = paragraph.chars().count();
        if current_len > 0 && current_len + 2 + len > TARGET_CHARS {
            out.push(std::mem::take(&mut current));
            current_len = 0;
        }
        if len > MAX_CHARS {
            out.extend(split_long(paragraph));
            continue;
        }
        if current_len > 0 {
            current.push_str("\n\n");
            current_len += 2;
        }
        current.push_str(paragraph);
        current_len += len;
    }
    if current_len > 0 {
        out.push(current);
    }
    out
}

/// Cuts one long paragraph into pieces of at most [`MAX_CHARS`].
fn split_long(paragraph: &str) -> Vec<String> {
    let chars: Vec<char> = paragraph.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let rest = chars.len() - start;
        if rest <= MAX_CHARS {
            push_piece(&mut out, &chars[start..]);
            break;
        }
        let window = &chars[start..start + MAX_CHARS];
        // Prefer a sentence end after the target length's first half.
        let min = TARGET_CHARS / 2;
        let cut = last_index(window, min, |c, next| {
            matches!(c, '.' | '!' | '?' | '।' | '\n') && next.is_none_or(char::is_whitespace)
        })
        .map(|i| i + 1)
        .or_else(|| last_index(window, min, |c, _| c.is_whitespace()))
        .unwrap_or(MAX_CHARS);
        push_piece(&mut out, &window[..cut]);
        start += cut;
    }
    out
}

/// The last index at or after `min` where `test(char, next char)` holds.
fn last_index(
    window: &[char],
    min: usize,
    test: impl Fn(char, Option<char>) -> bool,
) -> Option<usize> {
    (min..window.len())
        .rev()
        .find(|&i| test(window[i], window.get(i + 1).copied()))
}

fn push_piece(out: &mut Vec<String>, piece: &[char]) {
    let piece: String = piece.iter().collect();
    let piece = piece.trim();
    if !piece.is_empty() {
        out.push(piece.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_paragraphs_share_a_passage() {
        assert_eq!(
            chunks("One.\n\nTwo.\n\n\n\nThree."),
            vec!["One.\n\nTwo.\n\nThree."]
        );
        assert!(chunks("").is_empty());
    }

    #[test]
    fn passages_stay_near_the_target() {
        let paragraph = "word ".repeat(100); // 500 characters
        let text = [paragraph.trim(); 10].join("\n\n");
        let parts = chunks(&text);
        assert_eq!(parts.len(), 5);
        assert!(parts.iter().all(|p| p.chars().count() <= TARGET_CHARS));
    }

    #[test]
    fn long_paragraphs_are_cut_at_sentences() {
        let sentence = "এটি একটি দীর্ঘ বাক্য যা বারবার আসে। ";
        let text = sentence.repeat(200);
        let parts = chunks(&text);
        assert!(parts.len() > 1);
        for part in &parts {
            assert!(part.chars().count() <= MAX_CHARS);
            assert!(part.ends_with('।'), "{part}");
        }
        let joined: String = parts.join(" ");
        assert_eq!(
            joined.split_whitespace().count(),
            text.split_whitespace().count()
        );
    }

    #[test]
    fn text_without_spaces_is_still_cut() {
        let text = "x".repeat(4_000);
        let parts = chunks(&text);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.iter().map(|p| p.len()).sum::<usize>(), 4_000);
    }
}
