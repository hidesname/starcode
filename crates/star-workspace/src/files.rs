//! Fast `.gitignore`-respecting workspace file enumerator and pure-Rust fuzzy scorer
//! powering `@file` composer autocomplete.

use ignore::WalkBuilder;
use star_protocol::WorkspaceFileEntry;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(10);
const MAX_INDEXED_FILES: usize = 30_000;

struct CachedFiles {
    collected_at: Instant,
    files: Vec<String>,
}

static FILE_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedFiles>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Enumerate workspace-relative paths respecting `.gitignore` (cached briefly for instant keystrokes).
pub fn list_workspace_files(root: &Path) -> Vec<String> {
    if !root.is_dir() {
        return Vec::new();
    }
    let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    if let Ok(cache) = FILE_CACHE.lock() {
        if let Some(hit) = cache.get(&key) {
            if hit.collected_at.elapsed() < CACHE_TTL {
                return hit.files.clone();
            }
        }
    }

    let mut files = Vec::new();
    let walker = WalkBuilder::new(&key)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | ".star-worktrees" | ".star-data" | "node_modules" | "target"
            )
        })
        .build();

    for dent in walker.flatten() {
        if files.len() >= MAX_INDEXED_FILES {
            break;
        }
        if dent.file_type().is_some_and(|ft| ft.is_file()) {
            if let Ok(rel) = dent.path().strip_prefix(&key) {
                let norm = rel.to_string_lossy().replace('\\', "/");
                if !norm.is_empty() {
                    files.push(norm);
                }
            }
        }
    }
    files.sort();

    if let Ok(mut cache) = FILE_CACHE.lock() {
        if cache.len() > 24 {
            cache.retain(|_, v| v.collected_at.elapsed() < CACHE_TTL);
        }
        cache.insert(
            key,
            CachedFiles {
                collected_at: Instant::now(),
                files: files.clone(),
            },
        );
    }

    files
}

/// Search workspace files using a boundary-weighted pure-Rust fuzzy matcher.
pub fn search_workspace_files(root: &Path, query: &str, limit: usize) -> Vec<WorkspaceFileEntry> {
    let cap = limit.clamp(1, 100);
    let files = list_workspace_files(root);
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return files
            .into_iter()
            .take(cap)
            .map(|path| WorkspaceFileEntry { path, score: 0 })
            .collect();
    }

    let mut scored: Vec<WorkspaceFileEntry> = files
        .into_iter()
        .filter_map(|path| fuzzy_score(&q, &path).map(|score| WorkspaceFileEntry { path, score }))
        .collect();

    scored.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.path.len().cmp(&b.path.len()))
            .then_with(|| a.path.cmp(&b.path))
    });
    scored.truncate(cap);
    scored
}

/// Fast subsequence fuzzy scorer favoring filename matches, path-segment boundaries, and consecutive runs.
pub fn fuzzy_score(query_lower: &str, candidate: &str) -> Option<i32> {
    let q_bytes = query_lower.as_bytes();
    let cand_lower = candidate.to_ascii_lowercase();
    let c_bytes = cand_lower.as_bytes();

    if q_bytes.is_empty() {
        return Some(0);
    }
    if q_bytes.len() > c_bytes.len() {
        return None;
    }

    // Fast filename-only bonus check.
    let fname_start = cand_lower.rfind('/').map(|i| i + 1).unwrap_or(0);
    let mut qi = 0usize;
    let mut score: i32 = 0;
    let mut prev_match: Option<usize> = None;

    for (ci, &cb) in c_bytes.iter().enumerate() {
        if qi < q_bytes.len() && cb == q_bytes[qi] {
            let mut pts = 10;
            if ci == 0 || matches!(c_bytes[ci - 1], b'/' | b'_' | b'-' | b'.') {
                pts += 18;
            }
            if ci >= fname_start {
                pts += 12;
            }
            if prev_match == Some(ci.saturating_sub(1)) {
                pts += 14;
            }
            score += pts;
            prev_match = Some(ci);
            qi += 1;
        }
    }

    if qi != q_bytes.len() {
        return None;
    }

    let fname = &cand_lower[fname_start..];
    if fname == query_lower {
        score += 120;
    } else if fname.starts_with(query_lower) {
        score += 65;
    } else if fname.contains(query_lower) {
        score += 35;
    } else if cand_lower.contains(query_lower) {
        score += 20;
    }

    // Mild length penalty so shorter, tighter matches win ties.
    score -= (c_bytes.len() as i32) / 6;
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_ranks_basename_and_boundaries_highest() {
        let a = fuzzy_score("orch", "crates/star-server/src/orchestrator.rs").unwrap();
        let b = fuzzy_score("orch", "docs/archive/other_random_chart.md").unwrap();
        assert!(a > b, "expected {a} > {b}");
        assert!(fuzzy_score("zzz", "crates/star-server/src/orchestrator.rs").is_none());
    }
}
