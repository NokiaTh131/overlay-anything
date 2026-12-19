//! Small typo-tolerance helpers for the search fallback (no extra crate).

/// Optimal-string-alignment Damerau-Levenshtein distance over `char`s
/// (insert, delete, substitute, swap two adjacent chars), with an early exit:
/// returns `max + 1` as soon as the distance is known to exceed `max`.
pub fn damerau_levenshtein(a: &str, b: &str, max: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    damerau_levenshtein_chars(&a, &b, max)
}

pub fn damerau_levenshtein_chars(a: &[char], b: &[char], max: usize) -> usize {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > max {
        return max + 1;
    }
    if n == 0 || m == 0 {
        return n.max(m);
    }
    // Three rolling rows: i-2, i-1, i.
    let mut prev2 = vec![0usize; m + 1];
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut cur = vec![0usize; m + 1];
    for i in 1..=n {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return max + 1;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[m].min(max + 1)
}

/// Edits allowed for a query of `len` chars.
pub fn max_edits(len: usize) -> usize {
    match len {
        0..=3 => 0,
        4 => 1,
        5..=8 => 2,
        _ => 3,
    }
}

/// Best distance of `query` (lower-case, words separated by single spaces)
/// against `target` (lower-case): the whole target, or any run of consecutive
/// target words with the same word count as the query (so "parsnp" finds
/// "parsnip seeds"). A word-run match costs an extra half edit so the whole
/// name wins ties. Returns `None` above `max` edits.
pub fn best_distance(query: &[char], query_words: usize, target: &str, max: usize) -> Option<f64> {
    let t: Vec<char> = target.chars().collect();
    let mut best = damerau_levenshtein_chars(query, &t, max);
    let mut best_score = if best <= max { Some(best as f64) } else { None };
    if best == 0 {
        return best_score;
    }
    let words: Vec<&str> = target
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() > query_words {
        for win in words.windows(query_words.max(1)) {
            let w: Vec<char> = win.join(" ").chars().collect();
            let d = damerau_levenshtein_chars(query, &w, max);
            if d <= max && d < best {
                best = d;
                best_score = Some(d as f64 + 0.5);
            }
        }
    }
    best_score
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dl(a: &str, b: &str) -> usize {
        damerau_levenshtein(a, b, 10)
    }

    #[test]
    fn distances() {
        assert_eq!(dl("", ""), 0);
        assert_eq!(dl("abc", ""), 3);
        assert_eq!(dl("parsnp", "parsnip"), 1);
        assert_eq!(dl("abigial", "abigail"), 1);
        assert_eq!(dl("kitten", "sitting"), 3);
        assert_eq!(dl("ca", "ac"), 1);
        assert_eq!(dl("pierre", "pierre"), 0);
        assert_eq!(dl("café", "cafe"), 1);
    }

    #[test]
    fn early_exit() {
        assert_eq!(damerau_levenshtein("aaaaaaaa", "bbbbbbbb", 2), 3);
        assert_eq!(damerau_levenshtein("a", "abcdef", 2), 3);
    }

    #[test]
    fn word_windows() {
        let q: Vec<char> = "parsnp".chars().collect();
        assert_eq!(best_distance(&q, 1, "parsnip", 2), Some(1.0));
        assert_eq!(best_distance(&q, 1, "parsnip seeds", 2), Some(1.5));
        assert_eq!(best_distance(&q, 1, "abigail", 2), None);
    }
}
