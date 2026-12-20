use anyhow::{Context, Result, bail};
use ring::digest;
use star_protocol::{FileDiffStat, GitWorkspaceDiff};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::process::Command;

/// Inherited Git environment variables cleared before running isolated checkpoint/worktree
/// subprocesses so nested DevContainer or hook environments never corrupt our scratch index.
const SANITIZED_GIT_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
];

static WORKTREE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn worktree_lock_for(repo_path: &Path) -> Arc<tokio::sync::Mutex<()>> {
    let key = std::fs::canonicalize(repo_path).unwrap_or_else(|_| repo_path.to_path_buf());
    let mut map = WORKTREE_LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(key)
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

async fn run_git_env(
    cwd: &Path,
    args: &[&str],
    extra_env: &[(&str, &str)],
) -> Result<(bool, String, String)> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    for var in SANITIZED_GIT_VARS {
        cmd.env_remove(var);
    }
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .await
        .with_context(|| format!("failed to execute git {:?}", args))?;

    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    ))
}

async fn run_git(cwd: &Path, args: &[&str]) -> Result<(bool, String, String)> {
    run_git_env(cwd, args, &[]).await
}

fn scratch_index_path(cwd: &Path) -> Result<PathBuf> {
    let key = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    let digest = digest::digest(&digest::SHA256, key.to_string_lossy().as_bytes());
    let hex: String = digest.as_ref().iter().take(12).map(|b| format!("{b:02x}")).collect();
    let dir = std::env::temp_dir().join("star-code-checkpoints");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("{hex}.index")))
}

async fn ensure_worktrees_excluded(repo_path: &Path) {
    let Ok((ok, git_dir_raw, _)) = run_git(repo_path, &["rev-parse", "--git-common-dir"]).await else {
        return;
    };
    if !ok || git_dir_raw.trim().is_empty() {
        return;
    }
    let gd = PathBuf::from(git_dir_raw.trim());
    let git_dir = if gd.is_absolute() { gd } else { repo_path.join(gd) };
    let exclude = git_dir.join("info").join("exclude");
    if let Some(parent) = exclude.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    let existing = tokio::fs::read_to_string(&exclude).await.unwrap_or_default();
    if !existing.lines().any(|l| l.trim() == ".star-worktrees/") {
        let mut next = existing;
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(".star-worktrees/\n");
        let _ = tokio::fs::write(&exclude, next).await;
    }
}

/// Inspect branch, changed files (+additions / -deletions), and unified diff for a workspace directory.
pub async fn inspect_diff(cwd: &Path) -> Result<GitWorkspaceDiff> {
    if !cwd.exists() {
        return Ok(GitWorkspaceDiff {
            branch: "no-workspace".into(),
            is_git_repo: false,
            files: vec![],
            unified_diff: String::new(),
        });
    }

    let (ok, inside, _) = run_git(cwd, &["rev-parse", "--is-inside-work-tree"]).await?;
    if !ok || inside.trim() != "true" {
        return Ok(GitWorkspaceDiff {
            branch: "local".into(),
            is_git_repo: false,
            files: vec![],
            unified_diff: String::new(),
        });
    }

    let (_, branch_out, _) = run_git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let branch = {
        let trimmed = branch_out.trim();
        if trimmed.is_empty() {
            "HEAD".to_string()
        } else {
            trimmed.to_string()
        }
    };

    let mut stats: BTreeMap<String, FileDiffStat> = BTreeMap::new();

    // Parse tracked diff numstat (both staged + unstaged vs HEAD if HEAD exists, else working tree).
    let (head_ok, _, _) = run_git(cwd, &["rev-parse", "--verify", "HEAD"]).await?;
    let numstat_args: &[&str] = if head_ok {
        &["diff", "--numstat", "HEAD"]
    } else {
        &["diff", "--numstat"]
    };
    let (_, numstat_out, _) = run_git(cwd, numstat_args).await?;
    for line in numstat_out.lines() {
        let mut parts = line.split('\t');
        let add = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let del = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        if let Some(path) = parts.next() {
            let p = path.trim().to_string();
            if !p.is_empty() {
                stats.insert(
                    p.clone(),
                    FileDiffStat {
                        path: p,
                        additions: add,
                        deletions: del,
                        status: "modified".into(),
                    },
                );
            }
        }
    }

    // Merge porcelain status so untracked/added/deleted files show up too.
    let (_, porcelain_out, _) = run_git(cwd, &["status", "--porcelain"]).await?;
    for line in porcelain_out.lines() {
        if line.len() < 4 {
            continue;
        }
        let code = &line[0..2];
        let raw_path = line[3..].trim();
        let path = raw_path
            .split(" -> ")
            .last()
            .unwrap_or(raw_path)
            .trim_matches('"')
            .to_string();
        if path.is_empty() {
            continue;
        }
        let status = match code.trim() {
            "??" => "untracked",
            "A" | "AM" => "added",
            "D" => "deleted",
            "R" => "renamed",
            _ => "modified",
        };
        stats
            .entry(path.clone())
            .and_modify(|entry| entry.status = status.into())
            .or_insert_with(|| FileDiffStat {
                path,
                additions: 0,
                deletions: 0,
                status: status.into(),
            });
    }

    let diff_args: &[&str] = if head_ok {
        &["diff", "HEAD"]
    } else {
        &["diff"]
    };
    let (_, mut unified_diff, _) = run_git(cwd, diff_args).await?;
    // Cap unified diff payload at 256 KB so huge binaries/lockfiles never stall the UI.
    if unified_diff.len() > 262_144 {
        let mut cutoff = 262_144;
        while !unified_diff.is_char_boundary(cutoff) && cutoff > 0 {
            cutoff -= 1;
        }
        unified_diff.truncate(cutoff);
        unified_diff.push_str("\n\n... [diff truncated at 256 KB] ...\n");
    }

    Ok(GitWorkspaceDiff {
        branch,
        is_git_repo: true,
        files: stats.into_values().collect(),
        unified_diff,
    })
}

/// Create an isolated Git worktree for a thread under `<repo>/.star-worktrees/<slug>`.
/// Serialized per repository via an async mutex and excluded via `.git/info/exclude`.
pub async fn create_worktree(repo_path: &Path, thread_id: &str) -> Result<(String, PathBuf)> {
    let lock = worktree_lock_for(repo_path);
    let _guard = lock.lock().await;

    let (ok, inside, _) = run_git(repo_path, &["rev-parse", "--is-inside-work-tree"]).await?;
    if !ok || inside.trim() != "true" {
        bail!("{} is not a Git repository", repo_path.display());
    }

    ensure_worktrees_excluded(repo_path).await;

    let short: String = thread_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let slug = if short.is_empty() {
        "thread".to_string()
    } else {
        short.to_lowercase()
    };
    let branch = format!("star/{slug}");
    let worktrees_root = repo_path.join(".star-worktrees");
    tokio::fs::create_dir_all(&worktrees_root).await?;
    let wt_path = worktrees_root.join(&slug);
    let wt_str = wt_path.to_string_lossy().to_string();

    let (created, _, stderr) =
        run_git(repo_path, &["worktree", "add", "-b", &branch, &wt_str]).await?;
    if !created {
        bail!("git worktree add failed: {}", stderr.trim());
    }

    Ok((branch, wt_path))
}

/// Remove a previously created thread worktree cleanly (best-effort; ignores missing paths).
pub async fn remove_worktree(repo_path: &Path, worktree_path: &Path) -> Result<()> {
    let lock = worktree_lock_for(repo_path);
    let _guard = lock.lock().await;
    let wt_str = worktree_path.to_string_lossy().to_string();
    let (ok, _, _) = run_git(repo_path, &["worktree", "remove", "--force", &wt_str]).await?;
    if !ok && worktree_path.exists() {
        let _ = tokio::fs::remove_dir_all(worktree_path).await;
        let _ = run_git(repo_path, &["worktree", "prune"]).await;
    }
    Ok(())
}

/// Capture a non-intrusive full working-tree snapshot (BOTH tracked and non-ignored untracked
/// files!) into a hidden Git ref (`refs/star-code/checkpoints/<id>`) using a dedicated scratch
/// `GIT_INDEX_FILE` so the user's real Git index, stash, and active branch are never modified.
pub async fn capture_checkpoint(cwd: &Path, checkpoint_id: &str) -> Result<Option<String>> {
    let (ok, inside, _) = run_git(cwd, &["rev-parse", "--is-inside-work-tree"]).await?;
    if !ok || inside.trim() != "true" {
        return Ok(None);
    }
    let (head_ok, head_sha_raw, _) = run_git(cwd, &["rev-parse", "--verify", "HEAD"]).await?;
    let head_sha = head_sha_raw.trim().to_string();

    let idx_path = scratch_index_path(cwd)?;
    let _ = std::fs::remove_file(&idx_path);
    let idx_str = idx_path.to_string_lossy().to_string();
    let idx_env = [("GIT_INDEX_FILE", idx_str.as_str())];

    // Seed scratch index from HEAD if present, then stage all tracked + untracked (non-ignored) files.
    if head_ok && !head_sha.is_empty() {
        let _ = run_git_env(cwd, &["read-tree", &head_sha], &idx_env).await;
    }
    let (add_ok, _, add_err) = run_git_env(cwd, &["add", "-A", "--", "."], &idx_env).await?;
    if !add_ok {
        let _ = std::fs::remove_file(&idx_path);
        bail!("checkpoint staging failed: {}", add_err.trim());
    }
    let (tree_ok, tree_sha_raw, tree_err) = run_git_env(cwd, &["write-tree"], &idx_env).await?;
    let _ = std::fs::remove_file(&idx_path);
    if !tree_ok || tree_sha_raw.trim().is_empty() {
        bail!("checkpoint write-tree failed: {}", tree_err.trim());
    }
    let tree_sha = tree_sha_raw.trim().to_string();

    // Commit the snapshot tree (parented on HEAD when available) with deterministic bot identity.
    let commit_env = [
        ("GIT_AUTHOR_NAME", "Star Code"),
        ("GIT_AUTHOR_EMAIL", "checkpoint@starcode.local"),
        ("GIT_COMMITTER_NAME", "Star Code"),
        ("GIT_COMMITTER_EMAIL", "checkpoint@starcode.local"),
    ];
    let commit_args: Vec<&str> = if head_ok && !head_sha.is_empty() {
        vec!["commit-tree", &tree_sha, "-p", &head_sha, "-m", "star-code checkpoint"]
    } else {
        vec!["commit-tree", &tree_sha, "-m", "star-code checkpoint"]
    };
    let (commit_ok, commit_sha_raw, commit_err) =
        run_git_env(cwd, &commit_args, &commit_env).await?;
    if !commit_ok || commit_sha_raw.trim().is_empty() {
        bail!("checkpoint commit-tree failed: {}", commit_err.trim());
    }
    let commit_sha = commit_sha_raw.trim();

    let safe_id: String = checkpoint_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let ref_name = format!("refs/star-code/checkpoints/{safe_id}");
    let (ref_ok, _, stderr) = run_git(cwd, &["update-ref", &ref_name, commit_sha]).await?;
    if !ref_ok {
        bail!("failed to store checkpoint ref: {}", stderr.trim());
    }

    Ok(Some(ref_name))
}

/// Restore the working tree (BOTH tracked and non-ignored untracked files) from a previously
/// captured hidden checkpoint ref — removing files created *after* the checkpoint while
/// preserving `.git`, ignored artifacts (`target/`, `node_modules/`, `.env`), and the user's real index.
pub async fn rollback_checkpoint(cwd: &Path, git_ref: &str) -> Result<()> {
    let (ok, _, stderr) = run_git(cwd, &["rev-parse", "--verify", git_ref]).await?;
    if !ok {
        bail!("checkpoint ref {git_ref} not found: {}", stderr.trim());
    }

    let idx_path = scratch_index_path(cwd)?;
    let _ = std::fs::remove_file(&idx_path);
    let idx_str = idx_path.to_string_lossy().to_string();
    let idx_env = [("GIT_INDEX_FILE", idx_str.as_str())];

    // Snapshot current non-ignored working tree paths into the scratch index so `read-tree --reset -u`
    // cleanly removes any untracked files created after `git_ref` and restores exact `git_ref` contents.
    let _ = run_git_env(cwd, &["add", "-A", "--", "."], &idx_env).await;
    let (restore_ok, _, restore_err) =
        run_git_env(cwd, &["read-tree", "--reset", "-u", git_ref], &idx_env).await?;
    let _ = std::fs::remove_file(&idx_path);
    if !restore_ok {
        // Fallback: tracked checkout if read-tree hits a locked file.
        let (fb_ok, _, fb_err) = run_git(cwd, &["checkout", git_ref, "--", "."]).await?;
        if !fb_ok {
            bail!(
                "failed to restore checkpoint {git_ref}: {} (fallback: {})",
                restore_err.trim(),
                fb_err.trim()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn inspect_diff_handles_non_git_folder() {
        let dir = std::env::temp_dir().join(format!("star-non-git-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let diff = inspect_diff(&dir).await.unwrap();
        assert!(!diff.is_git_repo);
        assert!(diff.files.is_empty());
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }

    #[tokio::test]
    async fn checkpoint_captures_and_cleans_untracked_files_without_touching_index() {
        let dir = std::env::temp_dir().join(format!("star-cp-test-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let (ok, _, _) = run_git(&dir, &["init"]).await.unwrap();
        assert!(ok);
        let _ = run_git(&dir, &["config", "user.email", "test@example.com"]).await;
        let _ = run_git(&dir, &["config", "user.name", "Test"]).await;

        tokio::fs::write(dir.join(".gitignore"), "ignored.log\n").await.unwrap();
        tokio::fs::write(dir.join("a.txt"), "v1\n").await.unwrap();
        let _ = run_git(&dir, &["add", "."]).await;
        let _ = run_git(&dir, &["commit", "-m", "init"]).await;

        // Add an ignored file and an untracked file BEFORE checkpoint 1.
        tokio::fs::write(dir.join("ignored.log"), "keep-me\n").await.unwrap();
        tokio::fs::write(dir.join("pre_untracked.txt"), "before\n").await.unwrap();
        let cp1 = capture_checkpoint(&dir, "cp-1").await.unwrap().expect("cp1");

        // Now modify tracked a.txt AND create a NEW untracked file post-checkpoint.
        tokio::fs::write(dir.join("a.txt"), "v2-broken\n").await.unwrap();
        tokio::fs::write(dir.join("post_agent_file.txt"), "delete-on-rollback\n")
            .await
            .unwrap();
        tokio::fs::remove_file(dir.join("pre_untracked.txt")).await.unwrap();

        rollback_checkpoint(&dir, &cp1).await.unwrap();

        assert_eq!(
            tokio::fs::read_to_string(dir.join("a.txt"))
                .await
                .unwrap()
                .replace("\r\n", "\n"),
            "v1\n"
        );
        assert_eq!(
            tokio::fs::read_to_string(dir.join("pre_untracked.txt"))
                .await
                .unwrap()
                .replace("\r\n", "\n"),
            "before\n"
        );
        assert!(!dir.join("post_agent_file.txt").exists(), "post-checkpoint untracked file must be cleaned");
        assert!(dir.join("ignored.log").exists(), "gitignored files must be preserved");

        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
}
