use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde_json::Value;
use star_protocol::{
    ConnectorItem, CreateSkillRequest, Project, ProjectPullRequests, PullRequestItem, SkillItem,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

async fn run_cmd(program: &str, cwd: &Path, args: &[&str]) -> std::io::Result<(bool, String, String)> {
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().await?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    ))
}

/// Convert common Git remote URLs (SSH or HTTPS) into a browsable HTTPS repository URL.
pub fn normalize_remote_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    if cleaned.starts_with("https://") || cleaned.starts_with("http://") {
        return Some(cleaned.to_string());
    }
    if let Some(rest) = cleaned.strip_prefix("git@") {
        if let Some((host, path)) = rest.split_once(':') {
            return Some(format!("https://{host}/{}", path.trim_start_matches('/')));
        }
    }
    if let Some(rest) = cleaned.strip_prefix("ssh://git@") {
        return Some(format!("https://{rest}"));
    }
    None
}

/// Inspect Git branch, dirty file count, remote URL, and open GitHub PRs (when `gh` CLI is installed).
pub async fn inspect_project_prs(project: &Project) -> ProjectPullRequests {
    let cwd = Path::new(&project.path);
    if !cwd.exists() {
        return ProjectPullRequests {
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            project_path: project.path.clone(),
            branch: "missing".into(),
            is_git_repo: false,
            remote_url: None,
            gh_available: false,
            changed_files: 0,
            pull_requests: vec![],
            note: Some("Project directory does not exist on disk.".into()),
        };
    }

    let is_repo = match run_cmd("git", cwd, &["rev-parse", "--is-inside-work-tree"]).await {
        Ok((true, out, _)) if out.trim() == "true" => true,
        _ => false,
    };

    if !is_repo {
        return ProjectPullRequests {
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            project_path: project.path.clone(),
            branch: "local".into(),
            is_git_repo: false,
            remote_url: None,
            gh_available: false,
            changed_files: 0,
            pull_requests: vec![],
            note: Some("This folder is not a Git repository yet.".into()),
        };
    }

    let branch = match run_cmd("git", cwd, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
        Ok((true, out, _)) if !out.trim().is_empty() => out.trim().to_string(),
        _ => "HEAD".to_string(),
    };

    let remote_url = match run_cmd("git", cwd, &["config", "--get", "remote.origin.url"]).await {
        Ok((true, out, _)) => normalize_remote_url(&out),
        _ => None,
    };

    let changed_files = match run_cmd("git", cwd, &["status", "--porcelain"]).await {
        Ok((true, out, _)) => out.lines().filter(|l| !l.trim().is_empty()).count() as u32,
        _ => 0,
    };

    let gh_args = [
        "pr",
        "list",
        "--limit",
        "30",
        "--json",
        "number,title,state,url,headRefName,author,updatedAt,isDraft,reviewDecision",
    ];

    let (gh_available, pull_requests, note) = match run_cmd("gh", cwd, &gh_args).await {
        Ok((true, out, _)) => {
            let prs = parse_gh_pr_list(&out);
            (true, prs, None)
        }
        Ok((false, _, err)) => {
            let first_line = err
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|s| s.trim().to_string());
            (
                true,
                vec![],
                first_line.or_else(|| Some("Could not load pull requests from GitHub CLI.".into())),
            )
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
            false,
            vec![],
            Some(
                "Install GitHub CLI (gh) to list live pull requests here. Branch review and GitHub links work right away."
                    .into(),
            ),
        ),
        Err(err) => (
            false,
            vec![],
            Some(format!("Unable to query GitHub CLI: {err}")),
        ),
    };

    ProjectPullRequests {
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        project_path: project.path.clone(),
        branch,
        is_git_repo: true,
        remote_url,
        gh_available,
        changed_files,
        pull_requests,
        note,
    }
}

fn parse_gh_pr_list(raw: &str) -> Vec<PullRequestItem> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return vec![];
    };
    items
        .into_iter()
        .filter_map(|item| {
            let number = item.get("number")?.as_u64()?;
            let title = item.get("title")?.as_str()?.to_string();
            let state = item
                .get("state")
                .and_then(|v| v.as_str())
                .unwrap_or("OPEN")
                .to_string();
            let url = item
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let branch = item
                .get("headRefName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let author = item
                .get("author")
                .and_then(|a| a.get("login"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let is_draft = item
                .get("isDraft")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let review_decision = item
                .get("reviewDecision")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let updated_at = item
                .get("updatedAt")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            Some(PullRequestItem {
                number,
                title,
                state,
                url,
                branch,
                author,
                is_draft,
                review_decision,
                updated_at,
            })
        })
        .collect()
}

// ───────────────────────────── Skills discovery & authoring ─────────────────────────────

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

fn stable_path_id(path: &Path) -> String {
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in normalized.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("sk-{hash:016x}")
}

pub fn slugify_skill_name(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Parse optional YAML frontmatter (`name`, `description`) and body from a `SKILL.md` file.
pub fn parse_skill_markdown(raw: &str, fallback_name: &str) -> (String, String, String) {
    let normalized = raw.replace("\r\n", "\n");
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut body = normalized.as_str();

    if let Some(after_open) = normalized.strip_prefix("---\n") {
        if let Some(end_idx) = after_open.find("\n---") {
            let frontmatter = &after_open[..end_idx];
            let rest = &after_open[end_idx + 4..];
            body = rest.strip_prefix('\n').unwrap_or(rest);

            let fm_lines: Vec<&str> = frontmatter.lines().collect();
            let mut idx = 0;
            while idx < fm_lines.len() {
                let line = fm_lines[idx];
                let trimmed = line.trim();
                if let Some(val) = trimmed.strip_prefix("name:") {
                    let v = unquote_yaml(val);
                    if !v.is_empty() {
                        name = Some(v);
                    }
                    idx += 1;
                } else if let Some(val) = trimmed.strip_prefix("description:") {
                    let v = unquote_yaml(val);
                    let is_block = matches!(v.as_str(), "|" | ">" | "|-" | ">-" | "|+" | ">+");
                    if is_block || v.is_empty() {
                        let mut parts = Vec::new();
                        idx += 1;
                        while idx < fm_lines.len() {
                            let next = fm_lines[idx];
                            if next.starts_with(' ') || next.starts_with('\t') {
                                let piece = next.trim();
                                if !piece.is_empty() {
                                    parts.push(piece);
                                }
                                idx += 1;
                            } else if next.trim().is_empty() {
                                idx += 1;
                            } else {
                                break;
                            }
                        }
                        if !parts.is_empty() {
                            description = Some(parts.join(" "));
                        }
                    } else {
                        description = Some(v);
                        idx += 1;
                    }
                } else {
                    idx += 1;
                }
            }
        }
    }

    let final_name = name.unwrap_or_else(|| fallback_name.to_string());
    let final_desc = description.unwrap_or_else(|| {
        body.lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("Reusable instruction skill")
            .chars()
            .take(180)
            .collect()
    });

    (final_name, final_desc, body.trim().to_string())
}

fn unquote_yaml(raw: &str) -> String {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn scan_skills_root(
    root: &Path,
    scope: &str,
    source: &str,
    editable: bool,
    seen: &mut HashSet<String>,
    out: &mut Vec<SkillItem>,
) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let skill_file = dir.join("SKILL.md");
        if !skill_file.is_file() {
            continue;
        }
        let canonical = std::fs::canonicalize(&skill_file).unwrap_or_else(|_| skill_file.clone());
        let dedupe_key = canonical
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !seen.insert(dedupe_key) {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let fallback_name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("skill");
        let (name, description, body) = parse_skill_markdown(&raw, fallback_name);
        out.push(SkillItem {
            id: stable_path_id(&canonical),
            name,
            description,
            scope: scope.to_string(),
            source: source.to_string(),
            path: skill_file.to_string_lossy().to_string(),
            content: body,
            editable,
        });
    }
}

/// Discover `SKILL.md` skills across Star Code's custom directory, registered projects, and global agent directories.
pub fn discover_skills(projects: &[Project], data_dir: &Path) -> Vec<SkillItem> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    // 1. Star Code managed custom skills
    scan_skills_root(
        &data_dir.join("skills"),
        "custom",
        "Star Code",
        true,
        &mut seen,
        &mut out,
    );

    // 2. Registered project skill folders
    for project in projects {
        let base = Path::new(&project.path);
        for rel in [
            ".agents/skills",
            ".claude/skills",
            ".gemini/skills",
            ".codex/skills",
            "skills",
        ] {
            scan_skills_root(
                &base.join(rel),
                "project",
                &project.name,
                true,
                &mut seen,
                &mut out,
            );
        }
    }

    // 3. Global user skills (~/.claude, ~/.codex, ~/.gemini, ~/.agents)
    if let Some(home) = user_home_dir() {
        let globals = [
            (home.join(".agents").join("skills"), "Agents"),
            (home.join(".claude").join("skills"), "Claude"),
            (home.join(".codex").join("skills"), "Codex"),
            (home.join(".gemini").join("skills"), "Gemini"),
            (home.join(".gemini").join("antigravity").join("skills"), "Antigravity"),
        ];
        for (dir, label) in globals {
            scan_skills_root(&dir, "global", label, false, &mut seen, &mut out);
        }
    }

    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    out
}

/// Create a new `SKILL.md` file inside either the chosen project (`.agents/skills/<slug>`) or Star Code's custom skills directory.
pub fn create_skill(
    req: &CreateSkillRequest,
    project: Option<&Project>,
    data_dir: &Path,
) -> Result<SkillItem> {
    let clean_name = req.name.trim();
    if clean_name.is_empty() {
        bail!("Skill name cannot be empty");
    }
    let slug = slugify_skill_name(clean_name);
    if slug.is_empty() {
        bail!("Skill name must include letters or numbers");
    }

    let (base_root, scope, source) = match project {
        Some(p) => (
            PathBuf::from(&p.path).join(".agents").join("skills"),
            "project".to_string(),
            p.name.clone(),
        ),
        None => (
            data_dir.join("skills"),
            "custom".to_string(),
            "Star Code".to_string(),
        ),
    };

    let skill_dir = base_root.join(&slug);
    std::fs::create_dir_all(&skill_dir)
        .with_context(|| format!("create skill directory {}", skill_dir.display()))?;

    let safe_desc = req.description.trim().replace('\n', " ");
    let body = req.content.trim();
    let yaml_name = clean_name.replace('"', "\\\"");
    let yaml_desc = safe_desc.replace('"', "\\\"");
    let markdown = format!(
        "---\nname: \"{yaml_name}\"\ndescription: \"{yaml_desc}\"\n---\n\n{body}\n"
    );

    let skill_file = skill_dir.join("SKILL.md");
    std::fs::write(&skill_file, &markdown)
        .with_context(|| format!("write {}", skill_file.display()))?;

    let canonical = std::fs::canonicalize(&skill_file).unwrap_or_else(|_| skill_file.clone());
    Ok(SkillItem {
        id: stable_path_id(&canonical),
        name: clean_name.to_string(),
        description: if safe_desc.is_empty() {
            "Reusable instruction skill".to_string()
        } else {
            safe_desc
        },
        scope,
        source,
        path: skill_file.to_string_lossy().to_string(),
        content: body.to_string(),
        editable: true,
    })
}

/// Delete an editable Star Code or project skill by its discovered ID.
pub fn delete_skill_by_id(skill_id: &str, projects: &[Project], data_dir: &Path) -> Result<bool> {
    let discovered = discover_skills(projects, data_dir);
    let Some(target) = discovered.into_iter().find(|s| s.id == skill_id) else {
        return Ok(false);
    };
    if !target.editable {
        bail!("Global skills outside Star Code cannot be deleted here");
    }
    let file_path = PathBuf::from(&target.path);
    if file_path.is_file() {
        std::fs::remove_file(&file_path)
            .with_context(|| format!("remove {}", file_path.display()))?;
    }
    if let Some(parent) = file_path.parent() {
        let is_empty = std::fs::read_dir(parent)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if is_empty {
            let _ = std::fs::remove_dir(parent);
        }
    }
    Ok(true)
}

// ───────────────────────────── External MCP Connectors discovery ─────────────────────────────

/// Safely inspect local Claude / Antigravity / Codex MCP server registrations without reading secret env values.
pub fn discover_external_connectors() -> Vec<ConnectorItem> {
    let Some(home) = user_home_dir() else {
        return vec![];
    };
    let candidates = [
        (home.join(".claude.json"), "claude"),
        (home.join(".claude").join("settings.json"), "claude"),
        (
            home.join(".gemini")
                .join("antigravity-cli")
                .join("settings.json"),
            "antigravity",
        ),
        (home.join(".gemini").join("settings.json"), "antigravity"),
        (home.join(".codex").join("config.json"), "codex"),
    ];

    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    let now = Utc::now().to_rfc3339();

    for (path, source) in candidates {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(servers) = json.get("mcpServers").and_then(|v| v.as_object()) else {
            continue;
        };

        for (name, cfg) in servers {
            let key = (source.to_string(), name.to_ascii_lowercase());
            if !seen.insert(key) {
                continue;
            }
            let url = cfg
                .get("url")
                .or_else(|| cfg.get("serverUrl"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let command = cfg
                .get("command")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let args: Vec<String> = cfg
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let transport = if url.is_some() {
                "http".to_string()
            } else {
                "stdio".to_string()
            };
            let disabled = cfg
                .get("disabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let description = cfg
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Discovered from {source} configuration"));

            out.push(ConnectorItem {
                id: format!("ext:{source}:{name}"),
                name: name.clone(),
                transport,
                command,
                args,
                url,
                description,
                enabled: !disabled,
                source: source.to_string(),
                editable: false,
                status: String::new(),
                tool_count: 0,
                tool_names: Vec::new(),
                status_detail: None,
                created_at: now.clone(),
            });
        }
    }

    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_github_ssh_and_https_remotes() {
        assert_eq!(
            normalize_remote_url("git@github.com:starsides/star-code.git").as_deref(),
            Some("https://github.com/starsides/star-code")
        );
        assert_eq!(
            normalize_remote_url("https://github.com/starsides/star-code.git").as_deref(),
            Some("https://github.com/starsides/star-code")
        );
        assert_eq!(
            normalize_remote_url("ssh://git@github.com/starsides/star-code.git").as_deref(),
            Some("https://github.com/starsides/star-code")
        );
        assert_eq!(normalize_remote_url(""), None);
    }

    #[test]
    fn parses_skill_frontmatter_and_roundtrips_create_delete() {
        let md = "---\nname: \"PR Reviewer\"\ndescription: \"Audit pull requests thoroughly\"\n---\n\n# Steps\nCheck tests first.\n";
        let (name, desc, body) = parse_skill_markdown(md, "fallback");
        assert_eq!(name, "PR Reviewer");
        assert_eq!(desc, "Audit pull requests thoroughly");
        assert!(body.contains("Check tests first."));

        let folded = "---\nname: aside-desktop\ndescription: >-\n  Control desktop windows\n  and inspect screen state.\n---\nBody here.\n";
        let (fn_name, fn_desc, _) = parse_skill_markdown(folded, "fallback");
        assert_eq!(fn_name, "aside-desktop");
        assert_eq!(fn_desc, "Control desktop windows and inspect screen state.");

        let tmp = std::env::temp_dir().join(format!("star-hub-test-{}", uuid::Uuid::new_v4()));
        let req = CreateSkillRequest {
            name: "Security Audit".into(),
            description: "Inspect auth boundaries".into(),
            content: "Always check permissions.".into(),
            project_id: None,
        };
        let created = create_skill(&req, None, &tmp).unwrap();
        assert_eq!(created.scope, "custom");
        assert!(Path::new(&created.path).is_file());

        let found = discover_skills(&[], &tmp);
        assert!(found.iter().any(|s| s.id == created.id && s.name == "Security Audit"));

        assert!(delete_skill_by_id(&created.id, &[], &tmp).unwrap());
        assert!(!Path::new(&created.path).exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
