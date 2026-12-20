//! Pure-Rust workspace search tools (`grep_search` & `glob`) powered by `ignore`,
//! `grep-searcher`, `grep-regex`, and `globset` (100% MIT/Unlicense, zero shell injection).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use grep_regex::RegexMatcherBuilder;
use grep_searcher::sinks::UTF8;
use grep_searcher::{BinaryDetection, SearcherBuilder};
use ignore::WalkBuilder;

const MAX_GREP_MATCHES: usize = 200;
const MAX_GLOB_RESULTS: usize = 200;

#[derive(Debug, Clone)]
pub struct GrepOptions {
    pub pattern: String,
    pub path: Option<PathBuf>,
    pub include_glob: Option<String>,
    pub case_insensitive: bool,
    pub fixed_strings: bool,
    pub context_lines: usize,
    pub max_results: usize,
}

fn build_globset(pattern: &str) -> Result<GlobSet, String> {
    let mut builder = GlobSetBuilder::new();
    for raw in pattern.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let pat = if raw.contains('/') {
            raw.to_string()
        } else {
            format!("**/{raw}")
        };
        let glob = GlobBuilder::new(&pat)
            .literal_separator(false)
            .build()
            .map_err(|e| format!("Invalid glob '{raw}': {e}"))?;
        builder.add(glob);
        if let Ok(direct) = GlobBuilder::new(raw).literal_separator(false).build() {
            builder.add(direct);
        }
    }
    builder.build().map_err(|e| format!("Globset error: {e}"))
}

fn rel_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Pure-Rust `.gitignore`-aware regex/literal search across a file or directory.
pub fn grep_search_sync(cwd: &Path, opts: &GrepOptions) -> Result<String, String> {
    if opts.pattern.is_empty() {
        return Err("missing 'pattern'".into());
    }
    let root = match &opts.path {
        Some(p) => crate::tools::resolve_path(cwd, &p.to_string_lossy()),
        None => cwd.to_path_buf(),
    };
    if !root.exists() {
        return Err(format!("Path does not exist: {}", root.display()));
    }

    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(opts.case_insensitive)
        .fixed_strings(opts.fixed_strings)
        .build(&opts.pattern)
        .map_err(|e| format!("Invalid search pattern: {e}"))?;

    let include_set = match opts.include_glob.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(g) => Some(build_globset(g)?),
        None => None,
    };

    let limit = opts.max_results.clamp(1, MAX_GREP_MATCHES);
    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .line_number(true)
        .before_context(opts.context_lines.min(5))
        .after_context(opts.context_lines.min(5))
        .build();

    let mut matches_out: Vec<String> = Vec::new();
    let mut total_matches = 0usize;
    let mut truncated = false;

    let mut files: Vec<PathBuf> = Vec::new();
    if root.is_file() {
        files.push(root.clone());
    } else {
        let walker = WalkBuilder::new(&root)
            .hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                if e.file_type().is_some_and(|t| t.is_dir()) {
                    return !matches!(
                        name.as_ref(),
                        ".git" | "node_modules" | "target" | ".star-worktrees" | ".star-data"
                    );
                }
                true
            })
            .build();
        for entry in walker.flatten() {
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let p = entry.into_path();
            if let Some(gs) = &include_set {
                let rel = rel_posix(&root, &p);
                if !gs.is_match(&rel) {
                    continue;
                }
            }
            files.push(p);
        }
        files.sort();
    }

    let display_base = if root.is_dir() { cwd } else { cwd };
    for file in files {
        if total_matches >= limit {
            truncated = true;
            break;
        }
        let rel = rel_posix(display_base, &file);
        let remaining = limit.saturating_sub(total_matches);
        let mut file_hits = 0usize;
        let _ = searcher.search_path(
            &matcher,
            &file,
            UTF8(|lnum, line| {
                if file_hits >= remaining {
                    truncated = true;
                    return Ok(false);
                }
                file_hits += 1;
                let clean = line.trim_end_matches(&['\r', '\n'][..]);
                let snippet = if clean.len() > 260 {
                    let mut end = 260;
                    while end > 0 && !clean.is_char_boundary(end) {
                        end -= 1;
                    }
                    format!("{}...", &clean[..end])
                } else {
                    clean.to_string()
                };
                matches_out.push(format!("{rel}:{lnum}: {snippet}"));
                Ok(true)
            }),
        );
        total_matches += file_hits;
    }

    if matches_out.is_empty() {
        return Ok(format!("No matches found for '{}'.", opts.pattern));
    }
    let mut out = matches_out.join("\n");
    if truncated {
        out.push_str(&format!(
            "\n... [capped at {limit} matches; narrow with 'path' or 'glob']"
        ));
    }
    Ok(out)
}

/// Pure-Rust `.gitignore`-aware file globbing sorted by modification time (newest first).
pub fn glob_files_sync(
    cwd: &Path,
    pattern: &str,
    subpath: Option<&str>,
    limit: usize,
) -> Result<String, String> {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Err("missing 'pattern'".into());
    }
    let root = match subpath.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sub) => crate::tools::resolve_path(cwd, sub),
        None => cwd.to_path_buf(),
    };
    if !root.exists() {
        return Err(format!("Directory does not exist: {}", root.display()));
    }
    let gs = build_globset(pattern)?;
    let cap = limit.clamp(1, MAX_GLOB_RESULTS);

    let mut matched: Vec<(SystemTime, String)> = Vec::new();
    let walker = WalkBuilder::new(&root)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_some_and(|t| t.is_dir()) {
                return !matches!(
                    name.as_ref(),
                    ".git" | "node_modules" | "target" | ".star-worktrees" | ".star-data"
                );
            }
            true
        })
        .build();

    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.into_path();
        let rel_search = rel_posix(&root, &path);
        if !gs.is_match(&rel_search) {
            continue;
        }
        let mtime = path
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let rel_display = rel_posix(cwd, &path);
        matched.push((mtime, rel_display));
    }

    matched.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let total = matched.len();
    let lines: Vec<String> = matched.into_iter().take(cap).map(|(_, p)| p).collect();
    if lines.is_empty() {
        return Ok(format!("No files matched glob '{pattern}'."));
    }
    let mut out = lines.join("\n");
    if total > cap {
        out.push_str(&format!("\n... and {} more files", total - cap));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grep_and_glob_respect_gitignore_and_patterns() {
        let tmp = std::env::temp_dir().join(format!("star-search-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::create_dir_all(tmp.join(".git")).unwrap();
        std::fs::write(tmp.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(tmp.join("ignored.txt"), "needle secret\n").unwrap();
        std::fs::write(tmp.join("src/alpha.rs"), "fn needle_one() {}\n").unwrap();
        std::fs::write(tmp.join("src/beta.ts"), "const needleTwo = 1;\n").unwrap();

        let res = grep_search_sync(
            &tmp,
            &GrepOptions {
                pattern: "needle".into(),
                path: None,
                include_glob: Some("*.rs".into()),
                case_insensitive: true,
                fixed_strings: false,
                context_lines: 0,
                max_results: 50,
            },
        )
        .unwrap();
        assert!(res.contains("src/alpha.rs:1:"));
        assert!(!res.contains("beta.ts"));
        assert!(!res.contains("ignored.txt"));

        let gl = glob_files_sync(&tmp, "**/*.rs", None, 50).unwrap();
        assert_eq!(gl.trim(), "src/alpha.rs");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
