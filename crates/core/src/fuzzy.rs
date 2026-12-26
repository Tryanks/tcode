pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut qi = 0usize;
    let mut score = 0i32;
    let mut last: Option<usize> = None;
    for (ti, tc) in t.iter().enumerate() {
        if qi < q.len() && *tc == q[qi] {
            match last {
                Some(prev) if ti == prev + 1 => score += 10, // consecutive
                Some(_) => score += 1,
                None => score += 5 - (ti.min(5) as i32), // earlier first hit
            }
            last = Some(ti);
            qi += 1;
        }
    }
    if qi == q.len() {
        return Some(score);
    }
    spells_words(&text.to_lowercase(), &query.to_lowercase()).then_some(0)
}

pub fn spells_words(field: &str, token: &str) -> bool {
    let mut typed: Vec<(char, bool)> = Vec::new();
    let mut previous = ' ';
    for ch in token.chars() {
        if ch.is_alphanumeric() {
            let starts_run =
                !previous.is_alphanumeric() || ch.is_numeric() != previous.is_numeric();
            typed.push((ch, starts_run));
        }
        previous = ch;
    }
    let mut reached = vec![false; typed.len() + 1];
    reached[0] = true;
    for word in field.split(|ch: char| !ch.is_alphanumeric()) {
        for start in (0..typed.len()).rev() {
            if !reached[start] {
                continue;
            }
            let mut rest = word.chars();
            for end in start + 1..=typed.len() {
                if rest.next() != Some(typed[end - 1].0) {
                    break;
                }
                let run_ends = typed.get(end).is_none_or(|(_, starts_run)| *starts_run);
                if run_ends || rest.as_str().is_empty() {
                    reached[end] = true;
                }
            }
        }
    }
    !typed.is_empty() && reached[typed.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_found_however_its_words_are_separated() {
        for query in ["opus5.6", "opus-5.6", "fix/opus_5"] {
            assert!(
                fuzzy_score(query, "Fix Claude Opus 5.6").is_some(),
                "{query}"
            );
        }
        assert!(fuzzy_score("opus-4", "Fix Claude Opus 5.6").is_none());
        assert!(fuzzy_score("--", "Fix Claude Opus 5.6").is_none());
    }
}
