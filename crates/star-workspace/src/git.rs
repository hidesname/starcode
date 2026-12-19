use anyhow::{Context, Result, bail};
use star_protocol::{FileDiffStat, GitWorkspaceDiff};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tokio::process::Command;

async fn run_git(cwd: &Path, args: &[&str]) -> Result<(bool, String, String)> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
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
pub async fn create_worktree(repo_path: &Path, thread_id: &str) -> Result<(String, PathBuf)> {
    let (ok, inside, _) = run_git(repo_path, &["rev-parse", "--is-inside-work-tree"]).await?;
    if !ok || inside.trim() != "true" {
        bail!("{} is not a Git repository", repo_path.display());
    }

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

/// Capture a non-intrusive snapshot into a hidden Git ref (`refs/star-code/checkpoints/<id>`)
/// without creating commits on the user's active branch.
pub async fn capture_checkpoint(cwd: &Path, checkpoint_id: &str) -> Result<Option<String>> {
    let (ok, inside, _) = run_git(cwd, &["rev-parse", "--is-inside-work-tree"]).await?;
    if !ok || inside.trim() != "true" {
        return Ok(None);
    }
    let (head_ok, head_sha, _) = run_git(cwd, &["rev-parse", "--verify", "HEAD"]).await?;
    if !head_ok {
        return Ok(None);
    }

    // `git stash create` captures tracked working-tree + index changes into a dangling commit
    // without modifying the working tree or branch. If clean, anchor to HEAD.
    let (stash_ok, stash_sha, _) = run_git(cwd, &["stash", "create", "star-code checkpoint"]).await?;
    let commit_sha = if stash_ok && !stash_sha.trim().is_empty() {
        stash_sha.trim().to_string()
    } else {
        head_sha.trim().to_string()
    };

    let safe_id: String = checkpoint_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let ref_name = format!("refs/star-code/checkpoints/{safe_id}");
    let (ref_ok, _, stderr) = run_git(cwd, &["update-ref", &ref_name, &commit_sha]).await?;
    if !ref_ok {
        bail!("failed to store checkpoint ref: {}", stderr.trim());
    }

    Ok(Some(ref_name))
}

/// Restore tracked files from a previously captured hidden checkpoint ref.
pub async fn rollback_checkpoint(cwd: &Path, git_ref: &str) -> Result<()> {
    let (ok, _, stderr) = run_git(cwd, &["rev-parse", "--verify", git_ref]).await?;
    if !ok {
        bail!("checkpoint ref {git_ref} not found: {}", stderr.trim());
    }

    let (restore_ok, _, stderr) =
        run_git(cwd, &["checkout", git_ref, "--", "."]).await?;
    if !restore_ok {
        bail!("failed to restore checkpoint {git_ref}: {}", stderr.trim());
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
}
