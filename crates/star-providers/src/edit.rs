//! Surgical file editing (`edit_file`, `apply_patch`, `ssh_edit_file`) with:
//! - Per-file async mutexes to prevent concurrent write corruption
//! - Read-before-edit safety tracking
//! - 4-pass Unicode & whitespace fuzzy seek (exact -> trim-end -> trim -> Unicode-normalized)
//! - CRLF/LF and UTF-8 BOM preservation
//! - Line-number prefix stripping (`12 | code` -> `code`)
//! - Omission-placeholder guard (`// ... existing code ...`)
//! - Atomic multi-edit application and unified diff previews (`similar`)

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use similar::TextDiff;
use tokio::sync::Mutex as AsyncMutex;

static FILE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn file_lock(path: &Path) -> Arc<AsyncMutex<()>> {
    let key = normalize_key(path);
    let mut map = FILE_LOCKS.lock().unwrap_or_else(|p| p.into_inner());
    map.entry(key)
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

fn normalize_key(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        PathBuf::from(canonical.to_string_lossy().to_ascii_lowercase())
    }
    #[cfg(not(windows))]
    {
        canonical
    }
}

/// Tracks files read during the current turn to guard against blind edits.
#[derive(Debug, Default)]
pub struct ReadFileTracker {
    paths: Mutex<HashSet<PathBuf>>,
}

impl ReadFileTracker {
    pub fn record(&self, path: &Path) {
        let key = normalize_key(path);
        self.paths.lock().unwrap_or_else(|p| p.into_inner()).insert(key);
    }

    pub fn has_read(&self, path: &Path) -> bool {
        let key = normalize_key(path);
        self.paths.lock().unwrap_or_else(|p| p.into_inner()).contains(&key)
    }
}

#[derive(Debug, Clone)]
pub struct SingleEdit {
    pub old_string: String,
    pub new_string: String,
    pub replace_all: bool,
}

#[derive(Debug, Clone)]
pub struct EditResult {
    pub new_content: String,
    pub replacements: usize,
    pub unified_diff: String,
}

/// Detect whether raw bytes had a UTF-8 BOM and whether the file primarily uses CRLF.
fn split_bom_and_eol(raw: &str) -> (bool, bool, String) {
    let (has_bom, without_bom) = match raw.strip_prefix('\u{FEFF}') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let crlf_count = without_bom.matches("\r\n").count();
    let lf_only_count = without_bom.matches('\n').count().saturating_sub(crlf_count);
    let uses_crlf = crlf_count > 0 && crlf_count >= lf_only_count;
    let normalized = without_bom.replace("\r\n", "\n");
    (has_bom, uses_crlf, normalized)
}

fn restore_bom_and_eol(content_lf: &str, has_bom: bool, uses_crlf: bool) -> String {
    let body = if uses_crlf {
        content_lf.replace('\n', "\r\n")
    } else {
        content_lf.to_string()
    };
    if has_bom {
        format!("\u{FEFF}{body}")
    } else {
        body
    }
}

/// If EVERY non-empty line carries a copied line-number prefix (`12 | code`, `12: code`, `12\tcode`),
/// strip those prefixes safely. Leaves normal code untouched.
pub fn strip_line_number_prefixes(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let non_empty: Vec<&str> = lines.iter().copied().filter(|l| !l.trim().is_empty()).collect();
    if non_empty.len() < 2 {
        return text.to_string();
    }
    let strip_one = |line: &str| -> Option<String> {
        let trimmed_start = line.trim_start_matches(' ');
        let digit_len = trimmed_start.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digit_len == 0 || digit_len > 6 {
            return None;
        }
        let rest = &trimmed_start[digit_len..];
        if let Some(after) = rest.strip_prefix(" | ") {
            Some(after.to_string())
        } else if let Some(after) = rest.strip_prefix('|') {
            Some(after.strip_prefix(' ').unwrap_or(after).to_string())
        } else if let Some(after) = rest.strip_prefix(": ") {
            Some(after.to_string())
        } else if let Some(after) = rest.strip_prefix('\t') {
            Some(after.to_string())
        } else {
            None
        }
    };
    if !non_empty.iter().all(|l| strip_one(l).is_some()) {
        return text.to_string();
    }
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                String::new()
            } else {
                strip_one(l).unwrap_or_else(|| l.to_string())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Reject edits that introduce lazy placeholder comments not present in `old_string`.
pub fn detect_omission_placeholder(old_str: &str, new_str: &str) -> Option<&'static str> {
    const PATTERNS: &[&str] = &[
        "... existing code ...",
        "... rest of file ...",
        "... rest of code ...",
        "... unchanged ...",
        "... omitted ...",
        "... same as before ...",
        "... previous code ...",
        "... snip ...",
    ];
    let old_lower = old_str.to_ascii_lowercase();
    let new_lower = new_str.to_ascii_lowercase();
    for pat in PATTERNS {
        if new_lower.contains(pat) && !old_lower.contains(pat) {
            return Some(*pat);
        }
    }
    None
}

fn normalize_unicode_punct(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
            '\u{00A0}' | '\u{2007}' | '\u{202F}' => ' ',
            other => other,
        })
        .collect()
}

/// Find all byte ranges `(start, end)` in `content` matching `needle` using a 4-pass cascade:
/// 1. Exact substring
/// 2. Line-level trim-end match
/// 3. Line-level trim-both match
/// 4. Unicode punctuation normalized + trim-both line match
fn find_matches_cascade(content: &str, needle: &str) -> (Vec<(usize, usize)>, &'static str) {
    if needle.is_empty() {
        return (vec![], "empty");
    }

    // Pass 1: exact substring match
    let mut exact = Vec::new();
    let mut search_from = 0;
    while let Some(pos) = content[search_from..].find(needle) {
        let abs = search_from + pos;
        exact.push((abs, abs + needle.len()));
        search_from = abs + needle.len().max(1);
    }
    if !exact.is_empty() {
        return (exact, "exact");
    }

    // Line-indexed spans for passes 2-4
    let file_lines = line_byte_spans(content);
    let needle_lines: Vec<&str> = needle.split('\n').collect();
    if needle_lines.is_empty() || needle_lines.len() > file_lines.len() {
        return (vec![], "none");
    }

    // Pass 2: trim_end per line
    let m2 = match_line_windows(&file_lines, &needle_lines, |a, b| a.trim_end() == b.trim_end());
    if !m2.is_empty() {
        return (m2, "trim-end");
    }

    // Pass 3: trim both ends per line
    let m3 = match_line_windows(&file_lines, &needle_lines, |a, b| a.trim() == b.trim());
    if !m3.is_empty() {
        return (m3, "trim");
    }

    // Pass 4: Unicode punctuation normalization + trim
    let norm_needle: Vec<String> = needle_lines
        .iter()
        .map(|l| normalize_unicode_punct(l.trim()))
        .collect();
    let norm_file: Vec<String> = file_lines
        .iter()
        .map(|(l, _, _)| normalize_unicode_punct(l.trim()))
        .collect();
    let mut m4 = Vec::new();
    let win = norm_needle.len();
    let mut i = 0;
    while i + win <= norm_file.len() {
        if (0..win).all(|j| norm_file[i + j] == norm_needle[j]) {
            let start = file_lines[i].1;
            let end = file_lines[i + win - 1].2;
            m4.push((start, end));
            i += win;
        } else {
            i += 1;
        }
    }
    if !m4.is_empty() {
        return (m4, "unicode-fuzzy");
    }

    (vec![], "none")
}

/// Returns `(line_str_without_newline, byte_start, byte_end_without_newline)` for each line.
fn line_byte_spans(content: &str) -> Vec<(&str, usize, usize)> {
    let mut out = Vec::new();
    let mut offset = 0;
    for part in content.split('\n') {
        let end = offset + part.len();
        out.push((part, offset, end));
        offset = end + 1;
    }
    out
}

fn match_line_windows<F>(
    file_lines: &[(&str, usize, usize)],
    needle_lines: &[&str],
    eq: F,
) -> Vec<(usize, usize)>
where
    F: Fn(&str, &str) -> bool,
{
    let win = needle_lines.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i + win <= file_lines.len() {
        if (0..win).all(|j| eq(file_lines[i + j].0, needle_lines[j])) {
            let start = file_lines[i].1;
            let end = file_lines[i + win - 1].2;
            out.push((start, end));
            i += win;
        } else {
            i += 1;
        }
    }
    out
}

fn line_number_at(content: &str, byte_idx: usize) -> usize {
    content[..byte_idx.min(content.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

/// Adjust indentation of replacement text when matched via a trim pass.
fn first_non_empty_indent(s: &str) -> Option<&str> {
    s.split('\n')
        .find(|l| !l.trim().is_empty())
        .map(|l| &l[..l.len() - l.trim_start().len()])
}

fn adapt_indentation(matched_slice: &str, old_str: &str, new_str: &str) -> String {
    let Some(actual_indent) = first_non_empty_indent(matched_slice) else {
        return new_str.to_string();
    };
    let expected_indent = first_non_empty_indent(old_str).unwrap_or("");
    if actual_indent == expected_indent {
        return new_str.to_string();
    }
    new_str
        .split('\n')
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else if let Some(rest) = line.strip_prefix(expected_indent) {
                format!("{actual_indent}{rest}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Find the closest line region in `content` to help the model recover from a failed search.
fn closest_hint(content: &str, needle: &str) -> String {
    let file_lines: Vec<&str> = content.split('\n').collect();
    let needle_tokens: HashSet<String> = needle
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 2)
        .map(|t| t.to_ascii_lowercase())
        .collect();
    if needle_tokens.is_empty() || file_lines.is_empty() {
        return String::new();
    }
    let win = needle.split('\n').count().clamp(1, file_lines.len());
    let mut best_score = 0usize;
    let mut best_line = 0usize;
    for start in 0..=file_lines.len().saturating_sub(win) {
        let window_text = file_lines[start..start + win].join(" ").to_ascii_lowercase();
        let hits = needle_tokens
            .iter()
            .filter(|tok| window_text.contains(tok.as_str()))
            .count();
        if hits > best_score {
            best_score = hits;
            best_line = start;
        }
    }
    if best_score == 0 {
        return String::new();
    }
    let from = best_line.saturating_sub(2);
    let to = (best_line + win + 2).min(file_lines.len());
    let preview = file_lines[from..to]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{:>4} | {l}", from + i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    format!("\nClosest matching region around lines {}-{}:\n{preview}", from + 1, to)
}

/// Apply one or more edits atomically in memory and return the resulting text + unified diff.
pub fn apply_edits_in_memory(
    original_raw: &str,
    path_label: &str,
    edits: &[SingleEdit],
) -> Result<EditResult, String> {
    if edits.is_empty() {
        return Err("At least one edit is required.".into());
    }
    let (has_bom, uses_crlf, orig_lf) = split_bom_and_eol(original_raw);
    let mut current = orig_lf.clone();
    let mut total_replacements = 0usize;

    for (idx, edit) in edits.iter().enumerate() {
        let old_clean = strip_line_number_prefixes(&edit.old_string.replace("\r\n", "\n"));
        let new_clean = strip_line_number_prefixes(&edit.new_string.replace("\r\n", "\n"));

        if let Some(placeholder) = detect_omission_placeholder(&old_clean, &new_clean) {
            return Err(format!(
                "Edit #{} rejected: replacement contains omission placeholder '{placeholder}'. Provide the exact, complete replacement lines instead of placeholders.",
                idx + 1
            ));
        }

        if old_clean.is_empty() {
            if current.is_empty() {
                current = new_clean;
                total_replacements += 1;
                continue;
            }
            return Err(format!(
                "Edit #{}: old_string cannot be empty on a non-empty file.",
                idx + 1
            ));
        }
        if old_clean == new_clean {
            return Err(format!(
                "Edit #{}: old_string and new_string are identical (no-op).",
                idx + 1
            ));
        }

        let (matches, pass) = find_matches_cascade(&current, &old_clean);
        if matches.is_empty() {
            let hint = closest_hint(&current, &old_clean);
            return Err(format!(
                "Edit #{} failed: old_string not found in '{path_label}'. Re-read the file to copy exact lines.{hint}",
                idx + 1
            ));
        }
        if matches.len() > 1 && !edit.replace_all {
            let lines: Vec<String> = matches
                .iter()
                .map(|(s, _)| line_number_at(&current, *s).to_string())
                .take(8)
                .collect();
            return Err(format!(
                "Edit #{} is ambiguous: old_string matched {} locations in '{path_label}' (lines {}). Include 3-5 more surrounding context lines, or pass replace_all: true.",
                idx + 1,
                matches.len(),
                lines.join(", ")
            ));
        }

        // Apply from back to front so earlier byte offsets remain valid.
        for (start, end) in matches.iter().rev() {
            let replacement = if pass == "trim" || pass == "unicode-fuzzy" {
                adapt_indentation(&current[*start..*end], &old_clean, &new_clean)
            } else {
                new_clean.clone()
            };
            current.replace_range(*start..*end, &replacement);
            total_replacements += 1;
        }
    }

    let unified_diff = format_unified_diff(&orig_lf, &current, path_label);
    let final_raw = restore_bom_and_eol(&current, has_bom, uses_crlf);
    Ok(EditResult {
        new_content: final_raw,
        replacements: total_replacements,
        unified_diff,
    })
}

pub fn format_unified_diff(old_lf: &str, new_lf: &str, path_label: &str) -> String {
    let diff = TextDiff::from_lines(old_lf, new_lf);
    diff.unified_diff()
        .context_radius(3)
        .header(&format!("a/{path_label}"), &format!("b/{path_label}"))
        .to_string()
}

/// Apply `edit_file` to a local path with per-file locking and optional read-before-edit check.
pub async fn apply_local_edit_file(
    path: &Path,
    path_label: &str,
    edits: &[SingleEdit],
    tracker: Option<&ReadFileTracker>,
) -> Result<EditResult, String> {
    let lock = file_lock(path);
    let _guard = lock.lock().await;

    let exists = tokio::fs::try_exists(path).await.unwrap_or(false);
    if !exists {
        // Allow creating a brand-new file if single edit has empty old_string
        if edits.len() == 1 && edits[0].old_string.is_empty() {
            let res = apply_edits_in_memory("", path_label, edits)?;
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
            }
            tokio::fs::write(path, &res.new_content)
                .await
                .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
            if let Some(t) = tracker {
                t.record(path);
            }
            return Ok(res);
        }
        return Err(format!("File does not exist: {}", path.display()));
    }

    if let Some(t) = tracker {
        if !t.has_read(path) {
            return Err(format!(
                "Safety guard: call read_file on '{path_label}' before calling edit_file so you edit against current file contents."
            ));
        }
    }

    let bytes = tokio::fs::read(path)
        .await
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let raw = String::from_utf8(bytes)
        .map_err(|_| format!("File '{}' is not valid UTF-8.", path.display()))?;
    let res = apply_edits_in_memory(&raw, path_label, edits)?;

    tokio::fs::write(path, &res.new_content)
        .await
        .map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    Ok(res)
}

// ───────────────────────────── Codex/V4A `apply_patch` engine ─────────────────────────────

#[derive(Debug, Clone)]
enum PatchOp {
    Add { path: String, content: String },
    Delete { path: String },
    Update { path: String, move_to: Option<String>, hunks: Vec<PatchHunk> },
}

#[derive(Debug, Clone)]
struct PatchHunk {
    old_lines: Vec<String>,
    new_lines: Vec<String>,
}

fn parse_patch(patch_text: &str) -> Result<Vec<PatchOp>, String> {
    let normalized = patch_text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let start_idx = lines
        .iter()
        .position(|l| l.trim() == "*** Begin Patch")
        .ok_or_else(|| "Patch must start with '*** Begin Patch'".to_string())?;
    let end_idx = lines[start_idx + 1..]
        .iter()
        .position(|l| l.trim() == "*** End Patch")
        .map(|i| start_idx + 1 + i)
        .ok_or_else(|| "Patch must end with '*** End Patch'".to_string())?;

    let mut ops = Vec::new();
    let mut i = start_idx + 1;
    while i < end_idx {
        let line = lines[i];
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            let path = path.trim().to_string();
            i += 1;
            let mut body = Vec::new();
            while i < end_idx && !lines[i].starts_with("*** ") {
                let l = lines[i];
                if let Some(added) = l.strip_prefix('+') {
                    body.push(added);
                } else {
                    return Err(format!("Add File '{path}': expected '+' line, got: {l}"));
                }
                i += 1;
            }
            let mut content = body.join("\n");
            if !content.is_empty() {
                content.push('\n');
            }
            ops.push(PatchOp::Add { path, content });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            ops.push(PatchOp::Delete { path: path.trim().to_string() });
            i += 1;
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            let path = path.trim().to_string();
            i += 1;
            let move_to = if i < end_idx {
                if let Some(dest) = lines[i].strip_prefix("*** Move to: ") {
                    i += 1;
                    Some(dest.trim().to_string())
                } else {
                    None
                }
            } else {
                None
            };
            let mut hunks = Vec::new();
            while i < end_idx && !lines[i].starts_with("*** ") {
                if lines[i].starts_with("@@") {
                    i += 1;
                    let mut old_lines = Vec::new();
                    let mut new_lines = Vec::new();
                    while i < end_idx && !lines[i].starts_with("@@") && !lines[i].starts_with("*** ") {
                        let l = lines[i];
                        if l == "*** End of File" {
                            i += 1;
                            break;
                        }
                        if let Some(rest) = l.strip_prefix(' ') {
                            old_lines.push(rest.to_string());
                            new_lines.push(rest.to_string());
                        } else if let Some(rest) = l.strip_prefix('-') {
                            old_lines.push(rest.to_string());
                        } else if let Some(rest) = l.strip_prefix('+') {
                            new_lines.push(rest.to_string());
                        } else if l.is_empty() {
                            old_lines.push(String::new());
                            new_lines.push(String::new());
                        } else {
                            // Treat unprefixed line inside hunk as context
                            old_lines.push(l.to_string());
                            new_lines.push(l.to_string());
                        }
                        i += 1;
                    }
                    if !old_lines.is_empty() || !new_lines.is_empty() {
                        hunks.push(PatchHunk { old_lines, new_lines });
                    }
                } else {
                    i += 1;
                }
            }
            ops.push(PatchOp::Update { path, move_to, hunks });
        } else if line.trim().is_empty() {
            i += 1;
        } else {
            return Err(format!("Unexpected directive in patch: {line}"));
        }
    }

    if ops.is_empty() {
        return Err("Patch contained no file operations.".into());
    }
    Ok(ops)
}

/// Apply a multi-file `*** Begin Patch` atomically: validates every hunk in memory first, then writes.
pub async fn apply_patch_atomic(cwd: &Path, patch_text: &str) -> Result<String, String> {
    let ops = parse_patch(patch_text)?;

    enum PlannedWrite {
        Write { abs: PathBuf, content: String, label: String, diff: String },
        Delete { abs: PathBuf, label: String },
        Move { from: PathBuf, to: PathBuf, content: String, label: String, diff: String },
    }

    let mut plan: Vec<PlannedWrite> = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            PatchOp::Add { path, content } => {
                let abs = crate::tools::resolve_path(cwd, &path);
                let diff = format_unified_diff("", &content, &path);
                plan.push(PlannedWrite::Write { abs, content, label: path, diff });
            }
            PatchOp::Delete { path } => {
                let abs = crate::tools::resolve_path(cwd, &path);
                if !tokio::fs::try_exists(&abs).await.unwrap_or(false) {
                    return Err(format!("Cannot delete '{path}': file does not exist."));
                }
                plan.push(PlannedWrite::Delete { abs, label: path });
            }
            PatchOp::Update { path, move_to, hunks } => {
                let abs = crate::tools::resolve_path(cwd, &path);
                let bytes = tokio::fs::read(&abs)
                    .await
                    .map_err(|e| format!("Cannot read '{path}': {e}"))?;
                let raw = String::from_utf8(bytes)
                    .map_err(|_| format!("File '{path}' is not valid UTF-8."))?;
                let edits: Vec<SingleEdit> = hunks
                    .into_iter()
                    .map(|h| SingleEdit {
                        old_string: h.old_lines.join("\n"),
                        new_string: h.new_lines.join("\n"),
                        replace_all: false,
                    })
                    .collect();
                let res = if edits.is_empty() {
                    EditResult {
                        new_content: raw,
                        replacements: 0,
                        unified_diff: String::new(),
                    }
                } else {
                    apply_edits_in_memory(&raw, &path, &edits)?
                };
                if let Some(dest) = move_to {
                    let to = crate::tools::resolve_path(cwd, &dest);
                    plan.push(PlannedWrite::Move {
                        from: abs,
                        to,
                        content: res.new_content,
                        label: format!("{path} -> {dest}"),
                        diff: res.unified_diff,
                    });
                } else {
                    plan.push(PlannedWrite::Write {
                        abs,
                        content: res.new_content,
                        label: path,
                        diff: res.unified_diff,
                    });
                }
            }
        }
    }

    // Commit phase (all hunks validated!)
    let mut summary_lines = Vec::new();
    let mut diffs = Vec::new();
    for item in plan {
        match item {
            PlannedWrite::Write { abs, content, label, diff } => {
                let lock = file_lock(&abs);
                let _g = lock.lock().await;
                if let Some(parent) = abs.parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(|e| format!("Cannot create dir {}: {e}", parent.display()))?;
                }
                tokio::fs::write(&abs, &content)
                    .await
                    .map_err(|e| format!("Cannot write '{label}': {e}"))?;
                summary_lines.push(format!("M {label}"));
                if !diff.is_empty() {
                    diffs.push(diff);
                }
            }
            PlannedWrite::Delete { abs, label } => {
                let lock = file_lock(&abs);
                let _g = lock.lock().await;
                tokio::fs::remove_file(&abs)
                    .await
                    .map_err(|e| format!("Cannot delete '{label}': {e}"))?;
                summary_lines.push(format!("D {label}"));
            }
            PlannedWrite::Move { from, to, content, label, diff } => {
                if let Some(parent) = to.parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(|e| format!("Cannot create dir {}: {e}", parent.display()))?;
                }
                tokio::fs::write(&to, &content)
                    .await
                    .map_err(|e| format!("Cannot write moved file '{label}': {e}"))?;
                let _ = tokio::fs::remove_file(&from).await;
                summary_lines.push(format!("R {label}"));
                if !diff.is_empty() {
                    diffs.push(diff);
                }
            }
        }
    }

    let mut out = format!("Applied patch successfully:\n{}\n", summary_lines.join("\n"));
    if !diffs.is_empty() {
        out.push('\n');
        out.push_str(&diffs.join("\n"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_crlf_and_bom_and_handles_unicode_fuzzy_seek() {
        let orig = "\u{FEFF}fn greet() {\r\n    println!(\"hello — world\");\r\n}\r\n";
        // Pass straight dash & different indent to exercise pass 4
        let res = apply_edits_in_memory(
            orig,
            "src/lib.rs",
            &[SingleEdit {
                old_string: "  println!(\"hello - world\");".into(),
                new_string: "  println!(\"hi there\");".into(),
                replace_all: false,
            }],
        )
        .unwrap();
        assert!(res.new_content.starts_with('\u{FEFF}'));
        assert!(res.new_content.contains("\r\n    println!(\"hi there\");\r\n"));
        assert_eq!(res.replacements, 1);
        assert!(res.unified_diff.contains("-    println!(\"hello — world\");"));
        assert!(res.unified_diff.contains("+    println!(\"hi there\");"));
    }

    #[test]
    fn strips_line_number_prefixes_and_blocks_omission_placeholders() {
        let orig = "alpha\nbeta\ngamma\n";
        let res = apply_edits_in_memory(
            orig,
            "a.txt",
            &[SingleEdit {
                old_string: "1 | alpha\n2 | beta".into(),
                new_string: "1 | alpha\n2 | BETA".into(),
                replace_all: false,
            }],
        )
        .unwrap();
        assert_eq!(res.new_content, "alpha\nBETA\ngamma\n");

        let err = apply_edits_in_memory(
            orig,
            "a.txt",
            &[SingleEdit {
                old_string: "alpha".into(),
                new_string: "// ... existing code ...\nalpha".into(),
                replace_all: false,
            }],
        )
        .unwrap_err();
        assert!(err.contains("omission placeholder"));
    }

    #[test]
    fn ambiguity_reports_line_numbers_and_replace_all_works() {
        let orig = "foo\nbar\nfoo\n";
        let err = apply_edits_in_memory(
            orig,
            "dup.txt",
            &[SingleEdit {
                old_string: "foo".into(),
                new_string: "baz".into(),
                replace_all: false,
            }],
        )
        .unwrap_err();
        assert!(err.contains("lines 1, 3"));

        let ok = apply_edits_in_memory(
            orig,
            "dup.txt",
            &[SingleEdit {
                old_string: "foo".into(),
                new_string: "baz".into(),
                replace_all: true,
            }],
        )
        .unwrap();
        assert_eq!(ok.new_content, "baz\nbar\nbaz\n");
        assert_eq!(ok.replacements, 2);
    }

    #[tokio::test]
    async fn read_before_edit_and_atomic_apply_patch() {
        let tmp = std::env::temp_dir().join(format!("star-edit-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("demo.rs");
        std::fs::write(&file, "fn main() {\n    let x = 1;\n}\n").unwrap();

        let tracker = ReadFileTracker::default();
        // Should fail before reading
        let err = apply_local_edit_file(
            &file,
            "demo.rs",
            &[SingleEdit {
                old_string: "let x = 1;".into(),
                new_string: "let x = 2;".into(),
                replace_all: false,
            }],
            Some(&tracker),
        )
        .await
        .unwrap_err();
        assert!(err.contains("read_file"));

        tracker.record(&file);
        let ok = apply_local_edit_file(
            &file,
            "demo.rs",
            &[SingleEdit {
                old_string: "let x = 1;".into(),
                new_string: "let x = 2;".into(),
                replace_all: false,
            }],
            Some(&tracker),
        )
        .await
        .unwrap();
        assert_eq!(ok.replacements, 1);

        // Multi-file apply_patch (update + add)
        let patch = "*** Begin Patch\n\
*** Update File: demo.rs\n\
@@\n\
 fn main() {\n\
-    let x = 2;\n\
+    let x = 42;\n\
 }\n\
*** Add File: extra.txt\n\
+hello world\n\
*** End Patch";
        let out = apply_patch_atomic(&tmp, patch).await.unwrap();
        assert!(out.contains("M demo.rs"));
        assert!(out.contains("M extra.txt"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn main() {\n    let x = 42;\n}\n");
        assert_eq!(std::fs::read_to_string(tmp.join("extra.txt")).unwrap(), "hello world\n");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
