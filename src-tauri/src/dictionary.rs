use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Replacement {
    #[serde(default)]
    pub id: String,
    pub from: String,
    pub to: String,
}

pub fn normalize(vocabulary: &mut Vec<String>, replacements: &mut Vec<Replacement>) {
    let mut words = HashSet::new();
    vocabulary.retain_mut(|word| {
        *word = word.trim().to_owned();
        !word.is_empty() && words.insert(word.clone())
    });

    let mut sources = HashSet::new();
    replacements.retain_mut(|rule| {
        rule.from = rule.from.trim().to_owned();
        rule.to = rule.to.trim().to_owned();
        if rule.from.is_empty() || rule.to.is_empty() || !sources.insert(rule.from.to_lowercase()) {
            return false;
        }
        if rule.id.trim().is_empty() {
            rule.id = Uuid::new_v4().to_string();
        }
        true
    });
}

pub fn speakable(word: &str) -> bool {
    !word.trim().is_empty() && !word.contains(['@', '\n', '\r']) && !word.contains("://")
}

pub fn transcription(vocabulary: &[String], rules: &[Replacement]) -> (String, Vec<String>) {
    let mut seen = HashSet::new();
    let keywords = vocabulary
        .iter()
        .chain(
            rules
                .iter()
                .map(|r| if speakable(&r.to) { &r.to } else { &r.from }),
        )
        .filter(|s| speakable(s) && !s.contains(['<', '>']) && s.encode_utf16().count() <= 64)
        .filter(|s| seen.insert(s.as_str()))
        .take(50)
        .cloned()
        .collect();

    let mut prompt =
        "Desktop dictation into the clipboard. Transcribe speech as written text.".to_owned();
    seen.clear();
    let preferred: Vec<_> = vocabulary
        .iter()
        .chain(rules.iter().map(|r| &r.to).filter(|s| speakable(s)))
        .filter(|s| seen.insert(s.as_str()))
        .map(String::as_str)
        .take(40)
        .collect();
    if !preferred.is_empty() {
        let terms = format!(" Preferred terms: {}.", preferred.join(", "));
        if prompt.encode_utf16().count() + terms.encode_utf16().count() <= 1200 {
            prompt.push_str(&terms);
        }
    }

    for (index, rule) in rules.iter().take(20).enumerate() {
        let prefix = if index == 0 {
            " Spoken substitutions: "
        } else {
            "; "
        };
        let hint = format!("{prefix}\"{}\" → {}", rule.from, rule.to);
        if prompt.encode_utf16().count() + hint.encode_utf16().count() + 1 > 1200 {
            break;
        }
        prompt.push_str(&hint);
    }
    if !prompt.ends_with('.') {
        prompt.push('.');
    }
    (prompt, keywords)
}

pub fn cleanup_prompt(mut prompt: String, vocabulary: &[String], rules: &[Replacement]) -> String {
    let mut lines = Vec::new();
    if !rules.is_empty() {
        lines.push("Correction rules (apply exactly):".to_owned());
        for rule in rules.iter().take(40) {
            lines.push(format!("- Write {}, not \"{}\".", rule.to, rule.from));
        }
    }
    if !vocabulary.is_empty() {
        let terms = vocabulary[..vocabulary.len().min(40)].join(", ");
        lines.push(format!("Preferred terms: {terms}."));
    }
    if !lines.is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(&lines.join("\n"));
    }
    prompt
}

pub fn apply(mut text: String, rules: &[Replacement]) -> Result<String, String> {
    let mut ordered: Vec<_> = rules.iter().collect();
    ordered.sort_by_key(|r| std::cmp::Reverse(r.from.encode_utf16().count()));
    for rule in ordered {
        let words: Vec<_> = rule.from.split_whitespace().map(regex::escape).collect();
        let pattern = Regex::new(&format!("(?i){}", words.join(r"\s+")))
            .map_err(|error| format!("Invalid dictionary entry: {error}"))?;
        let mut result = String::new();
        let mut copied = 0;
        let mut start = 0;
        while let Some(m) = pattern.find_at(&text, start) {
            let left = text[..m.start()].chars().next_back();
            let right = text[m.end()..].chars().next();
            if left.is_some_and(char::is_alphanumeric) || right.is_some_and(char::is_alphanumeric) {
                start = m.start() + m.as_str().chars().next().unwrap().len_utf8();
                continue;
            }
            result.push_str(&text[copied..m.start()]);
            result.push_str(&rule.to);
            copied = m.end();
            start = copied;
        }
        if copied > 0 {
            result.push_str(&text[copied..]);
            text = result;
        }
    }
    Ok(text)
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[\p{L}\p{N}._%+-]+@[\p{L}\p{N}.-]+\.[\p{L}]{2,}|[\p{L}\p{N}]+(?:['’.-][\p{L}\p{N}]+)*",
    )
    .unwrap()
});

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "for", "from", "if", "in", "is", "it",
    "just", "like", "of", "on", "or", "please", "so", "that", "the", "this", "to", "was", "with",
    "am", "das", "dem", "den", "der", "des", "die", "du", "ein", "eine", "es", "ich", "im", "ist",
    "sie", "und", "von", "wir", "zu",
];

fn compact(text: &str) -> Vec<char> {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "@.äöüß".contains(*c))
        .collect()
}

// Update the last row of the longest-common-subsequence table in place.
fn extend_lcs<T: Eq>(row: &mut [usize], original: &[T], next: &T) {
    let mut previous = 0;
    for (i, item) in original.iter().enumerate() {
        let score = if item == next {
            previous + 1
        } else {
            row[i].max(row[i + 1])
        };
        previous = std::mem::replace(&mut row[i + 1], score);
    }
}

fn character_score(left: &str, right: &str) -> f64 {
    let (a, b) = (compact(left), compact(right));
    let mut row = vec![0; a.len() + 1];
    for c in &b {
        extend_lcs(&mut row, &a, c);
    }
    row[a.len()] as f64 / a.len().max(b.len()).max(1) as f64
}

// A copy can contain the surrounding document. Score each candidate incrementally
// so extending it by one word doesn't repeat every preceding character comparison.
fn best_window(original: &[String], edited: &[String]) -> Range<usize> {
    let limit = original.len() + 6;
    if original.len() > 40 {
        let start = edited
            .iter()
            .position(|word| word == &original[0])
            .unwrap_or(0);
        return start..(start + limit).min(edited.len());
    }

    let original_chars = compact(&original.concat());
    let chars: Vec<_> = edited.iter().map(|token| compact(token)).collect();
    let mut words = vec![0; original.len() + 1];
    let mut letters = vec![0; original_chars.len() + 1];
    let mut best = 0..0;
    let mut best_score = -1.;
    for start in 0..edited.len() {
        words.fill(0);
        letters.fill(0);
        let mut length = 0;
        for end in start..(start + limit).min(edited.len()) {
            extend_lcs(&mut words, original, &edited[end]);
            for c in &chars[end] {
                extend_lcs(&mut letters, &original_chars, c);
            }
            length += chars[end].len();
            let ratio = letters[original_chars.len()] as f64
                / original_chars.len().max(length).max(1) as f64;
            let score = words[original.len()] as f64 + ratio;
            if score > best_score || (score == best_score && end + 1 - start < best.len()) {
                best = start..end + 1;
                best_score = score;
            }
        }
    }
    best
}

// Return the aligned words. Gaps on both sides are possible corrections.
fn alignment(original: &[String], edited: &[String]) -> Vec<(usize, usize)> {
    let mut table = vec![vec![0; edited.len() + 1]; original.len() + 1];
    for (i, word) in original.iter().enumerate() {
        let (previous, next) = table.split_at_mut(i + 1);
        next[0].copy_from_slice(&previous[i]);
        extend_lcs(&mut next[0], edited, word);
    }
    let (mut i, mut j) = (original.len(), edited.len());
    let mut pairs = Vec::new();
    while i > 0 && j > 0 {
        if original[i - 1] == edited[j - 1] {
            i -= 1;
            j -= 1;
            pairs.push((i, j));
        } else if table[i][j - 1] >= table[i - 1][j] {
            j -= 1;
        } else {
            i -= 1;
        }
    }
    pairs.reverse();
    pairs
}

// Some(empty) still consumes the copy so it never counts towards triple-copy.
pub fn learn(original: &str, edited: &str, existing: &[Replacement]) -> Option<Vec<Replacement>> {
    // Alignment is quadratic. Large documents cannot be compared on the clipboard event loop.
    if original.encode_utf16().take(3001).count() > 3000
        || edited.encode_utf16().take(3001).count() > 3000
    {
        return None;
    }
    let source: Vec<_> = TOKEN.find_iter(original).map(|m| m.as_str()).collect();
    let copy: Vec<_> = TOKEN.find_iter(edited).map(|m| m.as_str()).collect();
    if source.is_empty() || copy.is_empty() {
        return None;
    }
    let a: Vec<_> = source.iter().map(|s| s.to_lowercase()).collect();
    let b: Vec<_> = copy.iter().map(|s| s.to_lowercase()).collect();
    if a == b {
        return Some(Vec::new());
    }
    let window = best_window(&a, &b);
    let aligned = alignment(&a, &b[window.clone()]);
    let copy = &copy[window];
    let similar = aligned.len() as f64 / a.len() as f64 >= 0.35;
    let mut seen: HashSet<_> = existing.iter().map(|r| r.from.to_lowercase()).collect();
    let mut changes = Vec::new();
    let mut substituted = false;
    let (mut left, mut right) = (0, 0);
    for (i, j) in aligned.into_iter().chain([(a.len(), copy.len())]) {
        let old = &source[left..i];
        let new = &copy[right..j];
        left = i + 1;
        right = j + 1;
        if old.is_empty() || new.is_empty() {
            continue;
        }
        substituted = true;
        let from = old.join(" ");
        let to = new.join(" ");
        let max_from = if from.contains('@') || to.contains('@') {
            12
        } else {
            8
        };
        if old.len() > max_from
            || new.len() > 8
            || from.to_lowercase() == to.to_lowercase()
            || old
                .iter()
                .chain(new)
                .all(|s| STOPWORDS.contains(&s.to_lowercase().as_str()))
            || character_score(&from, &to) < 0.4
            || !seen.insert(from.to_lowercase())
        {
            continue;
        }
        changes.push(Replacement {
            id: Uuid::new_v4().to_string(),
            from,
            to,
        });
        if changes.len() == 4 {
            break;
        }
    }
    (similar || (substituted && character_score(original, &copy.join(" ")) >= 0.5))
        .then_some(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: &str, to: &str) -> Replacement {
        Replacement {
            id: String::new(),
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn large_documents_do_not_trigger_dictionary_alignment() {
        let document = "word ".repeat(1000);
        assert!(learn(&document, &document, &[]).is_none());
        assert!(learn("word", &document, &[]).is_none());
    }

    #[test]
    fn normalize_and_apply_phrases_longest_first() {
        let mut vocab = vec![" PasteAI ".into(), "PasteAI".into()];
        let mut rules = vec![
            rule("paste", "PASTE"),
            rule("Paste AI", "PasteAI"),
            rule("PASTE", "x"),
            rule("a+b", "$5"),
        ];
        normalize(&mut vocab, &mut rules);
        assert_eq!(vocab, ["PasteAI"]);
        assert_eq!(rules.len(), 3);
        assert!(!rules[0].id.is_empty());
        let text = apply("PASTE\nAI, paste! xpaste äpaste a+b a+b".into(), &rules).unwrap();
        assert_eq!(text, "PasteAI, PASTE! xpaste äpaste $5 $5");
    }

    #[test]
    fn filters_keywords_and_limits_the_session_prompt() {
        let rules = [
            rule("support", "support@example.org"),
            rule("Paste AI", "PasteAI"),
        ];
        let (prompt, keywords) = transcription(&["<>".into(), "X".repeat(1200)], &rules);
        assert!(prompt.encode_utf16().count() <= 1200);
        assert_eq!(keywords, ["support", "PasteAI"]);
        assert!(prompt.contains("Spoken substitutions"));
    }

    #[test]
    fn a_rejected_partial_word_does_not_consume_a_later_phrase() {
        let text = apply("ab b b!".into(), &[rule("b b", "Bravo")]).unwrap();
        assert_eq!(text, "ab Bravo!");
    }

    #[test]
    fn distinguishes_corrected_unchanged_and_unrelated_copies() {
        let original = "Das Projekt heißt Paste AI heute";
        let edited = "Hallo. Das Projekt heißt PasteAI heute. Viele Grüße.";
        let suggestions = learn(original, edited, &[]).unwrap();
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].from, "Paste AI");
        assert_eq!(suggestions[0].to, "PasteAI");
        assert!(learn(original, edited, &suggestions).unwrap().is_empty());
        assert!(learn(original, original, &[]).unwrap().is_empty());
        assert!(learn(original, "completely unrelated", &[]).is_none());
    }
}
