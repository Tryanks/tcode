use std::path::Path;

use tcode_core::fuzzy::spells_words;
use tcode_protocol::PathEntry;

pub fn relativize_to_workspace(path: &str, cwd: &Path) -> String {
    Path::new(path)
        .strip_prefix(cwd)
        .map(|relative| relative.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_owned())
}

pub fn filter_entries<'a>(
    entries: &'a [PathEntry],
    query: &str,
    limit: usize,
) -> Vec<&'a PathEntry> {
    if query.is_empty() {
        return entries.iter().take(limit).collect();
    }
    let q = query.to_lowercase();
    let mut scored: Vec<(u8, usize, &PathEntry)> = Vec::new();
    for entry in entries {
        let base = entry.basename.to_lowercase();
        let path = entry.rel_path.to_lowercase();
        let rank = if base.starts_with(&q) {
            0
        } else if base.contains(&q) {
            1
        } else if path.contains(&q) {
            2
        } else if !spells_words(&path, &q) {
            continue;
        } else if spells_words(&base, &q) {
            3
        } else {
            4
        };
        scored.push((rank, entry.rel_path.len(), entry));
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.rel_path.cmp(&b.2.rel_path))
    });
    scored.into_iter().take(limit).map(|(_, _, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_results_rank_basename_before_path_and_apply_the_limit_after_sorting() {
        let entries = [
            "src/compo/other.rs",
            "z/composer.rs",
            "docs/decompose.md",
            "a/composer.rs",
            "src/ui/composer_trigger.rs",
            "unrelated.rs",
        ]
        .map(|path| PathEntry {
            rel_path: path.into(),
            basename: path.rsplit('/').next().unwrap().into(),
            parent: String::new(),
            is_dir: false,
        });
        let paths = |query, limit| {
            filter_entries(&entries, query, limit)
                .into_iter()
                .map(|entry| entry.rel_path.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            paths("COMPO", 10),
            [
                "a/composer.rs",
                "z/composer.rs",
                "src/ui/composer_trigger.rs",
                "docs/decompose.md",
                "src/compo/other.rs",
            ]
        );
        assert_eq!(paths("composertrigger", 10), ["src/ui/composer_trigger.rs"]);
        assert_eq!(
            paths("src/composer-trigger", 10),
            ["src/ui/composer_trigger.rs"]
        );
        assert_eq!(paths("compo", 2), ["a/composer.rs", "z/composer.rs"]);
        assert_eq!(paths("", 2), ["src/compo/other.rs", "z/composer.rs"]);
        assert!(paths("compo", 0).is_empty());
        assert!(paths("missing", 10).is_empty());
    }
}
