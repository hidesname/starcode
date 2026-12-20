//! Bounded project rules discovery (`AGENTS.md`, `CLAUDE.md`, `.cursor/rules/*.mdc`,
//! `.starcode/rules.md`), progressive-disclosure `SKILL.md` catalog, and Workspace Trust gating.

use globset::{GlobBuilder, GlobSetBuilder};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Hard cap on total auto-injected project instructions so giant files never blow context budgets.
pub const DEFAULT_MAX_RULE_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone)]
pub struct LoadedRule {
    pub path: String,
    pub content: String,
    pub always_apply: bool,
    pub globs: Vec<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    pub path: String,
    pub scope: String,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceInstructions {
    pub root: PathBuf,
    pub trusted: bool,
    /// Relative paths of all detected project rule files (populated even when untrusted so UI can prompt).
    pub detected_rule_files: Vec<String>,
    pub detected_project_skill_count: usize,
    /// Rules always included in the static Context Epoch system prompt (empty if untrusted).
    pub always_rules: Vec<LoadedRule>,
    /// Rules conditionally triggered when an agent reads/edits files matching their globs (empty if untrusted).
    pub glob_rules: Vec<LoadedRule>,
    /// Compact skill metadata (name + description) for progressive disclosure; full bodies loaded via `load_skill`.
    pub skill_summaries: Vec<SkillSummary>,
}

impl WorkspaceInstructions {
    /// Render the frozen Context Epoch prompt block for always-applied rules + progressive skill index.
    pub fn render_system_block(&self) -> Option<String> {
        let mut out = String::new();
        if !self.always_rules.is_empty() {
            out.push_str("<project_instructions>\n");
            for r in &self.always_rules {
                out.push_str(&format!("--- {} ---\n{}\n\n", r.path, r.content.trim()));
            }
            out.push_str("</project_instructions>");
        }
        if !self.skill_summaries.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(
                "<available_skills>\n\
                 Call `load_skill` with a skill name before performing specialized tasks matching its description:\n",
            );
            for sk in &self.skill_summaries {
                let desc = if sk.description.is_empty() {
                    "Reusable skill playbook"
                } else {
                    sk.description.as_str()
                };
                out.push_str(&format!("- `{}` ({}): {}\n", sk.name, sk.scope, desc));
            }
            out.push_str("</available_skills>");
        }
        if out.is_empty() { None } else { Some(out) }
    }

    /// Return any glob-scoped rules matching `rel_path` (e.g. `crates/foo/src/lib.rs`).
    pub fn matching_glob_rules(&self, rel_path: &str) -> Vec<&LoadedRule> {
        let norm = rel_path.replace('\\', "/");
        let norm = norm.trim_start_matches("./");
        self.glob_rules
            .iter()
            .filter(|r| matches_any_glob(&r.globs, norm))
            .collect()
    }
}

/// Normalize a workspace path for consistent trust-table lookups across platforms.
pub fn normalize_workspace_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = resolved.to_string_lossy().to_string();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let clean = stripped.replace('\\', "/").trim_end_matches('/').to_string();
    #[cfg(windows)]
    {
        clean.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        clean
    }
}

/// Locate the enclosing Git repository root (stopping cleanly at filesystem root).
pub fn find_repo_root(cwd: &Path) -> PathBuf {
    let mut cur = cwd.to_path_buf();
    for _ in 0..32 {
        if cur.join(".git").exists() {
            return cur;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent.to_path_buf();
    }
    cwd.to_path_buf()
}

/// Discover project rules and skills bounded strictly inside `[repo_root ..= cwd]`.
/// When `trusted == false`, project rules and project skills are counted/listed for the UI
/// prompt banner ONLY — zero untrusted rule content or project skills are loaded into prompts!
pub fn discover_workspace_instructions(
    cwd: &Path,
    trusted: bool,
    max_bytes: usize,
) -> WorkspaceInstructions {
    let repo_root = find_repo_root(cwd);
    let mut out = WorkspaceInstructions {
        root: repo_root.clone(),
        trusted,
        ..Default::default()
    };

    if !cwd.exists() {
        return out;
    }

    // Build ordered path chain from repo_root -> ... -> cwd (root rules first, subdir overrides after).
    let mut chain = Vec::new();
    let mut cur = cwd.to_path_buf();
    for _ in 0..32 {
        chain.push(cur.clone());
        if cur == repo_root {
            break;
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent.to_path_buf();
    }
    chain.reverse();

    let mut used_bytes = 0usize;
    let mut seen_paths = BTreeSet::new();
    let budget = max_bytes.max(1024);

    let root_rule_names = [
        "AGENTS.md",
        "AGENTS.override.md",
        "CLAUDE.md",
        "CLAUDE.local.md",
    ];

    for dir in &chain {
        for fname in &root_rule_names {
            let p = dir.join(fname);
            if p.is_file() {
                let rel = rel_display(&repo_root, &p);
                if seen_paths.insert(rel.clone()) {
                    out.detected_rule_files.push(rel.clone());
                    if trusted && used_bytes < budget {
                        if let Ok(raw) = std::fs::read_to_string(&p) {
                            let content = cap_bytes(raw.trim(), budget - used_bytes);
                            if !content.is_empty() {
                                used_bytes += content.len();
                                out.always_rules.push(LoadedRule {
                                    path: rel,
                                    content,
                                    always_apply: true,
                                    globs: vec![],
                                    description: None,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // Check `.starcode/rules.md` and `.cursor/rules/*.mdc` + `.claude/rules/*.md` + `.starcode/rules/*.md`
    let single_extra = repo_root.join(".starcode").join("rules.md");
    if single_extra.is_file() {
        let rel = rel_display(&repo_root, &single_extra);
        if seen_paths.insert(rel.clone()) {
            out.detected_rule_files.push(rel.clone());
            if trusted && used_bytes < budget {
                if let Ok(raw) = std::fs::read_to_string(&single_extra) {
                    let content = cap_bytes(raw.trim(), budget - used_bytes);
                    if !content.is_empty() {
                        used_bytes += content.len();
                        out.always_rules.push(LoadedRule {
                            path: rel,
                            content,
                            always_apply: true,
                            globs: vec![],
                            description: None,
                        });
                    }
                }
            }
        }
    }

    let rule_dirs = [
        repo_root.join(".cursor").join("rules"),
        repo_root.join(".claude").join("rules"),
        repo_root.join(".starcode").join("rules"),
    ];
    for rdir in &rule_dirs {
        let Ok(rd) = std::fs::read_dir(rdir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("mdc"))
            })
            .collect();
        files.sort();

        for p in files {
            let rel = rel_display(&repo_root, &p);
            if !seen_paths.insert(rel.clone()) {
                continue;
            }
            out.detected_rule_files.push(rel.clone());
            if !trusted {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(&p) else {
                continue;
            };
            let (meta, body) = parse_rule_frontmatter(&raw);
            let body = body.trim();
            if body.is_empty() {
                continue;
            }
            if meta.always_apply || meta.globs.is_empty() {
                if used_bytes < budget {
                    let content = cap_bytes(body, budget - used_bytes);
                    used_bytes += content.len();
                    out.always_rules.push(LoadedRule {
                        path: rel,
                        content,
                        always_apply: true,
                        globs: meta.globs,
                        description: meta.description,
                    });
                }
            } else {
                out.glob_rules.push(LoadedRule {
                    path: rel,
                    content: cap_bytes(body, 8192),
                    always_apply: false,
                    globs: meta.globs,
                    description: meta.description,
                });
            }
        }
    }

    // Discover project-local skills (counted when untrusted; only injected when trusted).
    let mut seen_skills = BTreeSet::new();
    let project_skill_roots = [
        repo_root.join(".agents").join("skills"),
        repo_root.join(".claude").join("skills"),
        repo_root.join(".starcode").join("skills"),
    ];
    for sroot in &project_skill_roots {
        for sk in scan_skill_dir(sroot, "project") {
            out.detected_project_skill_count += 1;
            if trusted && seen_skills.insert(sk.name.to_ascii_lowercase()) {
                out.skill_summaries.push(sk);
            }
        }
    }

    // Global user skills are always trusted (owned by the user in their home directory).
    if let Some(home) = user_home_dir() {
        let global_roots = [
            home.join(".starcode").join("skills"),
            home.join(".agents").join("skills"),
            home.join(".claude").join("skills"),
        ];
        for groot in &global_roots {
            for sk in scan_skill_dir(groot, "global") {
                if seen_skills.insert(sk.name.to_ascii_lowercase()) {
                    out.skill_summaries.push(sk);
                }
            }
        }
    }

    out
}

/// Load the full body of a skill by name from trusted project or global skill directories.
pub fn load_skill_by_name(cwd: &Path, trusted: bool, name: &str) -> Option<(String, String)> {
    let needle = name.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let instr = discover_workspace_instructions(cwd, trusted, DEFAULT_MAX_RULE_BYTES);
    let found = instr
        .skill_summaries
        .into_iter()
        .find(|s| s.name.to_ascii_lowercase() == needle)?;
    let content = std::fs::read_to_string(&found.path).ok()?;
    Some((found.path, content))
}

#[derive(Default)]
struct RuleFrontmatter {
    always_apply: bool,
    globs: Vec<String>,
    description: Option<String>,
}

fn parse_rule_frontmatter(raw: &str) -> (RuleFrontmatter, &str) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let Some(rest) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    else {
        return (RuleFrontmatter::default(), trimmed);
    };
    let Some(end) = rest.find("\n---") else {
        return (RuleFrontmatter::default(), trimmed);
    };
    let yaml = &rest[..end];
    let after = &rest[end + 4..];
    let body = after
        .strip_prefix("\r\n")
        .or_else(|| after.strip_prefix('\n'))
        .unwrap_or(after);

    let mut meta = RuleFrontmatter::default();
    let mut in_globs_list = false;
    for line in yaml.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if in_globs_list {
            if let Some(item) = t.strip_prefix("- ") {
                let g = item.trim().trim_matches(|c| c == '"' || c == '\'');
                if !g.is_empty() {
                    meta.globs.push(g.to_string());
                }
                continue;
            }
            in_globs_list = false;
        }
        if let Some((k, v)) = t.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "alwaysapply" | "always_apply" => {
                    meta.always_apply = val.eq_ignore_ascii_case("true");
                }
                "description" => {
                    let d = val.trim_matches(|c| c == '"' || c == '\'').trim();
                    if !d.is_empty() {
                        meta.description = Some(d.to_string());
                    }
                }
                "globs" | "paths" => {
                    if val.is_empty() {
                        in_globs_list = true;
                    } else if let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                        for part in inner.split(',') {
                            let g = part.trim().trim_matches(|c| c == '"' || c == '\'');
                            if !g.is_empty() {
                                meta.globs.push(g.to_string());
                            }
                        }
                    } else {
                        for part in val.split(',') {
                            let g = part.trim().trim_matches(|c| c == '"' || c == '\'');
                            if !g.is_empty() {
                                meta.globs.push(g.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    (meta, body)
}

fn matches_any_glob(globs: &[String], rel_path: &str) -> bool {
    if globs.is_empty() {
        return false;
    }
    let mut builder = GlobSetBuilder::new();
    for g in globs {
        let pattern = g.replace('\\', "/");
        if let Ok(compiled) = GlobBuilder::new(&pattern).literal_separator(false).build() {
            builder.add(compiled);
        }
    }
    builder
        .build()
        .map(|set| set.is_match(rel_path))
        .unwrap_or(false)
}

fn scan_skill_dir(root: &Path, scope: &str) -> Vec<SkillSummary> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for entry in entries {
        let skill_file = if entry.is_dir() {
            entry.join("SKILL.md")
        } else if entry
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            entry.clone()
        } else {
            continue;
        };
        if !skill_file.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let fallback_name = entry
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();
        let (name, desc) = parse_skill_header(&raw, &fallback_name);
        out.push(SkillSummary {
            name,
            description: desc,
            path: skill_file.to_string_lossy().to_string(),
            scope: scope.to_string(),
        });
    }
    out
}

fn parse_skill_header(raw: &str, fallback_name: &str) -> (String, String) {
    let trimmed = raw.trim_start_matches('\u{feff}');
    let mut name = fallback_name.to_string();
    let mut desc = String::new();
    if let Some(rest) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
    {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let val = v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
                    if k.trim().eq_ignore_ascii_case("name") && !val.is_empty() {
                        name = val.to_string();
                    } else if k.trim().eq_ignore_ascii_case("description") && !val.is_empty() {
                        desc = val.to_string();
                    }
                }
            }
        }
    }
    if desc.is_empty() {
        for line in trimmed.lines() {
            let l = line.trim();
            if !l.is_empty() && !l.starts_with('#') && !l.starts_with("---") {
                desc = cap_bytes(l, 160);
                break;
            }
        }
    }
    (name, desc)
}

fn rel_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn cap_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_workspace_detects_rules_but_injects_nothing() {
        let root = std::env::temp_dir().join(format!("star-rules-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join(".cursor/rules")).unwrap();
        std::fs::create_dir_all(root.join(".agents/skills/rust-check")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "Always run cargo test.").unwrap();
        std::fs::write(
            root.join(".cursor/rules/rust.mdc"),
            "---\ndescription: Rust rules\nglobs: [\"**/*.rs\"]\nalwaysApply: false\n---\nUse Result everywhere.",
        )
        .unwrap();
        std::fs::write(
            root.join(".agents/skills/rust-check/SKILL.md"),
            "---\nname: rust-check\ndescription: Run clippy and tests\n---\nBody here",
        )
        .unwrap();

        let untrusted = discover_workspace_instructions(&root, false, DEFAULT_MAX_RULE_BYTES);
        assert!(!untrusted.trusted);
        assert_eq!(untrusted.detected_rule_files.len(), 2);
        assert_eq!(untrusted.detected_project_skill_count, 1);
        assert!(untrusted.always_rules.is_empty());
        assert!(untrusted.glob_rules.is_empty());

        let trusted = discover_workspace_instructions(&root, true, DEFAULT_MAX_RULE_BYTES);
        assert!(trusted.trusted);
        assert_eq!(trusted.always_rules.len(), 1);
        assert_eq!(trusted.always_rules[0].path, "AGENTS.md");
        assert_eq!(trusted.glob_rules.len(), 1);
        assert_eq!(trusted.matching_glob_rules("crates/foo/src/lib.rs").len(), 1);
        assert_eq!(trusted.matching_glob_rules("web/src/app.js").len(), 0);
        assert!(trusted.skill_summaries.iter().any(|s| s.name == "rust-check"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
