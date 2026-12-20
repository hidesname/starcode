use crate::auth_manager::{
    complete_manual_auth_code, disconnect_provider_account, handle_oauth_callback,
    oauth_callback_html, resolve_provider_for_run, start_provider_auth, test_provider_account,
};
use crate::error::ApiError;
use crate::orchestrator::{DispatchResult, dispatch_user_message, stop_thread_run};
use crate::state::AppState;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use star_protocol::{
    AddProjectScriptRequest, AnswerQuestionRequest, AppSettings, ApprovalDecisionRequest,
    ApprovalRequest, AuthFlowSessionView, BootstrapSnapshot, CancelProviderAuthRequest, ChatMessage,
    CompleteProviderAuthRequest, ConnectorItem, CreateIdeaRequest, CreateProjectRequest,
    CreateScheduledTaskRequest, CreateSkillRequest, CreateThreadRequest, ForkThreadRequest,
    GitWorkspaceDiff, HostTelemetry, IdeaItem, InstallUpdateRequest, InstallUpdateResult,
    MessageRole, ModelSelection, OpenExplorerRequest, OwnerConfigView, PickFolderRequest, Project,
    ProjectPullRequests, ProviderAccountView, ProviderAuthActionResult, ProviderAuthState,
    ProviderKind, ProviderView, RewindMode, RewindThreadRequest, RunTerminalRequest,
    SaveOwnerConfigRequest, ScheduledTask, SendMessageRequest, ServerEvent,
    SetWorkspaceTrustRequest, SkillItem, SshConfigCandidate, SshExecRequest, SshExecResult,
    SshHostView, SshInstallRequest, SshTestResult, StartProviderAuthRequest, TelemetryPreview,
    ThreadDetail, ThreadSummary, TurnMode, UpdateCheckResult, UpdateIdeaRequest,
    UpdateProjectRequest, UpdateScheduledTaskRequest, UpsertConnectorRequest,
    UpsertProviderRequest, UpsertSshHostRequest, UsageSummary, WorkspaceFileEntry,
    WorkspaceTrustStatus,
};
use star_providers::{ProbeResult, ProviderAuthInfo, ProviderRunner, supports_cli_auth};
use star_store::ThreadUpdate;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

pub fn api_router() -> Router<AppState> {
    Router::new()
        .route("/bootstrap", get(get_bootstrap))
        .route("/telemetry", get(get_telemetry))
        .route("/telemetry/preview", get(get_telemetry_preview))
        .route("/updates/check", get(check_updates))
        .route("/updates/install", post(install_update))
        .route(
            "/owner/config",
            get(get_owner_config)
                .post(save_owner_config)
                .delete(clear_owner_config),
        )
        .route("/owner/stats", get(get_owner_stats))
        .route("/subagents/{conversation_id}", get(get_subagent_transcript))
        .route("/quotas", get(get_quotas))
        .route("/usage", get(get_usage))
        .route("/projects", get(list_projects).post(create_project))
        .route(
            "/projects/icons",
            post(upload_project_icon).layer(DefaultBodyLimit::max(4 * 1024 * 1024)),
        )
        .route("/projects/icons/{file}", get(get_project_icon))
        .route(
            "/projects/{id}",
            axum::routing::patch(update_project).delete(delete_project),
        )
        .route("/projects/{id}/scripts", post(add_project_script))
        .route("/projects/{id}/files", get(search_project_files))
        .route("/threads", get(list_threads).post(create_thread))
        .route(
            "/threads/{id}",
            get(get_thread_detail)
                .patch(update_thread)
                .delete(delete_thread),
        )
        .route("/threads/{id}/messages", post(send_message))
        .route("/threads/{id}/files", get(search_thread_files))
        .route("/threads/{id}/rewind", post(rewind_thread))
        .route("/threads/{id}/fork", post(fork_thread))
        .route("/threads/{id}/handoff", post(handoff_thread))
        .route("/threads/{id}/queue/{queue_id}", delete(cancel_queued_message))
        .route("/threads/{id}/stop", post(stop_thread))
        .route("/threads/{id}/settle", post(settle_thread))
        .route(
            "/threads/{id}/checkpoints/{checkpoint_id}/rollback",
            post(rollback_checkpoint),
        )
        .route("/threads/{id}/diff", get(get_thread_diff))
        .route("/approvals/{id}", post(decide_approval))
        .route("/questions/{id}", post(answer_question))
        .route("/providers", get(list_providers).post(upsert_provider))
        .route("/providers/{id}", delete(delete_provider))
        .route("/providers/{id}/test", post(test_provider))
        .route("/providers/{id}/auth", post(refresh_provider_auth))
        .route("/providers/{id}/auth/start", post(start_provider_auth_v2))
        .route("/providers/{id}/auth/complete", post(complete_provider_auth_v2))
        .route("/providers/{id}/auth/cancel", post(cancel_provider_auth_v2))
        .route("/providers/{id}/accounts", get(list_provider_accounts_handler))
        .route(
            "/providers/{id}/accounts/{account_id}",
            delete(disconnect_provider_account_handler),
        )
        .route(
            "/providers/{id}/accounts/{account_id}/activate",
            post(activate_provider_account_handler),
        )
        .route(
            "/providers/{id}/accounts/{account_id}/test",
            post(test_provider_account_handler),
        )
        .route("/providers/{id}/login", post(start_provider_login))
        .route("/providers/{id}/login/cancel", post(cancel_provider_login))
        .route("/providers/{id}/logout", post(logout_provider))
        .route("/auth/oauth/callback", get(oauth_callback_handler))
        .route("/settings", get(get_settings).put(save_settings))
        .route(
            "/appearance/background",
            get(get_custom_background)
                .post(upload_custom_background)
                .delete(delete_custom_background)
                .layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/workspace/open-explorer", post(open_explorer))
        .route("/workspace/pick-folder", post(pick_folder))
        .route("/workspace/prs", get(list_workspace_prs))
        .route(
            "/workspace/trust",
            get(get_workspace_trust).post(set_workspace_trust),
        )
        .route("/scheduled", get(list_scheduled).post(create_scheduled))
        .route(
            "/scheduled/{id}",
            axum::routing::patch(update_scheduled).delete(delete_scheduled),
        )
        .route("/scheduled/{id}/run", post(run_scheduled_now))
        .route("/ideas", get(list_ideas).post(create_idea))
        .route(
            "/ideas/{id}",
            axum::routing::patch(update_idea).delete(delete_idea),
        )
        .route("/skills", get(list_skills).post(create_skill))
        .route("/skills/{id}", delete(delete_skill))
        .route("/connectors", get(list_connectors).post(upsert_connector))
        .route("/connectors/refresh", post(refresh_connectors))
        .route("/connectors/{id}", delete(delete_connector))
        .route("/ssh/hosts", get(list_ssh_hosts).post(upsert_ssh_host))
        .route("/ssh/discover", get(discover_ssh_hosts))
        .route("/ssh/hosts/{id}", delete(delete_ssh_host))
        .route("/ssh/hosts/{id}/test", post(test_ssh_host))
        .route("/ssh/hosts/{id}/reset-key", post(reset_ssh_host_key))
        .route("/ssh/hosts/{id}/exec", post(exec_ssh_host))
        .route("/ssh/hosts/{id}/install", post(install_ssh_host_packages))
        .route("/terminal/shells", get(list_terminal_shells))
        .route("/terminal/run", post(run_terminal))
}

async fn get_bootstrap(State(state): State<AppState>) -> Result<Json<BootstrapSnapshot>, ApiError> {
    Ok(Json(state.bootstrap_snapshot()?))
}

async fn get_telemetry(State(state): State<AppState>) -> Result<Json<HostTelemetry>, ApiError> {
    Ok(Json(state.telemetry.refresh().await))
}

#[derive(Debug, Deserialize, Default)]
struct UsageQuery {
    range: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct QuotaQuery {
    force: Option<String>,
}

async fn get_quotas(
    State(state): State<AppState>,
    Query(query): Query<QuotaQuery>,
) -> Result<Json<Vec<star_protocol::ProviderQuotaSnapshot>>, ApiError> {
    let force = query
        .force
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    Ok(Json(state.refresh_provider_quotas(force).await))
}

async fn get_usage(
    State(state): State<AppState>,
    Query(query): Query<UsageQuery>,
) -> Result<Json<UsageSummary>, ApiError> {
    let range = match query.range.as_deref().unwrap_or("all") {
        "24h" => "24h",
        "7d" => "7d",
        "30d" => "30d",
        _ => "all",
    };
    let since = match range {
        "24h" => Some((chrono::Utc::now() - chrono::Duration::hours(24)).to_rfc3339()),
        "7d" => Some((chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339()),
        "30d" => Some((chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339()),
        _ => None,
    };

    let models = state.store.usage_by_model(since.as_deref())?;
    let total_turns: u64 = models.iter().map(|m| m.turns).sum();
    let total_input_tokens: u64 = models.iter().map(|m| m.input_tokens).sum();
    let total_output_tokens: u64 = models.iter().map(|m| m.output_tokens).sum();
    let total_cost_usd: f64 = models.iter().map(|m| m.cost_usd).sum();
    let tps_values: Vec<f64> = models.iter().filter_map(|m| m.avg_tokens_per_sec).collect();
    let avg_tokens_per_sec = if tps_values.is_empty() {
        None
    } else {
        Some(tps_values.iter().sum::<f64>() / tps_values.len() as f64)
    };

    let quotas = state.refresh_provider_quotas(true).await;

    Ok(Json(UsageSummary {
        range: range.to_string(),
        total_turns,
        total_input_tokens,
        total_output_tokens,
        total_cost_usd,
        avg_tokens_per_sec,
        models,
        quotas,
    }))
}

async fn list_projects(State(state): State<AppState>) -> Result<Json<Vec<Project>>, ApiError> {
    Ok(Json(state.store.list_projects()?))
}

async fn create_project(
    State(state): State<AppState>,
    Json(req): Json<CreateProjectRequest>,
) -> Result<Json<Project>, ApiError> {
    if req.name.trim().is_empty() || req.path.trim().is_empty() {
        return Err(ApiError::bad_request("Project name and path are required"));
    }
    let project = state.store.create_project(&req)?;
    if let Ok(projects) = state.store.list_projects() {
        state.broadcast(ServerEvent::ProjectsUpdated { projects });
    }
    Ok(Json(project))
}

async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateProjectRequest>,
) -> Result<Json<Project>, ApiError> {
    let project = state.store.update_project(&id, &req)?;
    if let Ok(projects) = state.store.list_projects() {
        state.broadcast(ServerEvent::ProjectsUpdated { projects });
    }
    Ok(Json(project))
}

async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.store.delete_project(&id)?;
    if let Ok(projects) = state.store.list_projects() {
        state.broadcast(ServerEvent::ProjectsUpdated { projects });
    }
    Ok(Json(json!({ "ok": true })))
}

async fn add_project_script(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AddProjectScriptRequest>,
) -> Result<Json<Project>, ApiError> {
    if req.name.trim().is_empty() || req.command.trim().is_empty() {
        return Err(ApiError::bad_request("Script name and command are required"));
    }
    let project = state.store.add_project_script(&id, &req)?;
    if let Ok(projects) = state.store.list_projects() {
        state.broadcast(ServerEvent::ProjectsUpdated { projects });
    }
    Ok(Json(project))
}

async fn list_threads(State(state): State<AppState>) -> Result<Json<Vec<ThreadSummary>>, ApiError> {
    Ok(Json(state.store.list_threads()?))
}

async fn create_thread(
    State(state): State<AppState>,
    Json(req): Json<CreateThreadRequest>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let mut summary = state.store.create_thread(&req)?;

    // Optionally provision an isolated Git worktree for Code threads (never for Chat threads).
    if req.kind != star_protocol::ThreadKind::Chat && req.create_worktree.unwrap_or(false) {
        if let Some(pid) = summary.project_id.as_deref() {
            if let Ok(project) = state.store.get_project(pid) {
                if let Ok((branch, wt_path)) =
                    star_workspace::create_worktree(&PathBuf::from(&project.path), &summary.id)
                        .await
                {
                    summary = state.store.update_thread(
                        &summary.id,
                        &ThreadUpdate {
                            branch: Some(branch),
                            worktree_path: Some(wt_path.to_string_lossy().to_string()),
                            ..Default::default()
                        },
                    )?;
                }
            }
        }
    }

    state.broadcast(ServerEvent::ThreadUpdated {
        thread: summary.clone(),
    });
    let detail = state.store.get_thread_detail(&summary.id)?;
    Ok(Json(detail))
}

async fn get_thread_detail(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let mut detail = state.store.get_thread_detail(&id)?;
    if let Some(live) = state.live_message_snapshot(&id) {
        if let Some(slot) = detail.messages.iter_mut().find(|m| m.id == live.id) {
            *slot = live;
        }
    }
    detail.todos = state.get_thread_todos(&id);
    detail.queued_messages = state.list_queued_views(&id);
    detail.pending_questions = state.pending_questions_for_thread(&id);
    Ok(Json(detail))
}

async fn update_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(update): Json<ThreadUpdate>,
) -> Result<Json<ThreadSummary>, ApiError> {
    let summary = state.store.update_thread(&id, &update)?;
    state.broadcast(ServerEvent::ThreadUpdated {
        thread: summary.clone(),
    });
    Ok(Json(summary))
}

async fn delete_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let existing = state.store.get_thread(&id).ok();
    stop_thread_run(&state, &id);
    state.store.delete_thread(&id)?;
    if let Some(t) = existing {
        if let (Some(wt), Some(pid)) = (t.worktree_path, t.project_id) {
            if let Ok(proj) = state.store.get_project(&pid) {
                let repo = PathBuf::from(&proj.path);
                let wt_path = PathBuf::from(&wt);
                tokio::spawn(async move {
                    let _ = star_workspace::remove_worktree(&repo, &wt_path).await;
                });
            }
        }
    }
    state.broadcast(ServerEvent::ThreadDeleted { thread_id: id });
    Ok(Json(json!({ "ok": true })))
}

async fn send_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> Result<Json<Value>, ApiError> {
    match dispatch_user_message(state, id, req).await? {
        DispatchResult::Started { user_message, run_id } => Ok(Json(json!({
            "userMessage": user_message,
            "runId": run_id,
            "queued": false
        }))),
        DispatchResult::Queued { item } => Ok(Json(json!({
            "queued": true,
            "queuedItem": item
        }))),
    }
}

#[derive(Debug, Deserialize, Default)]
struct FileSearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

async fn search_project_files(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<FileSearchQuery>,
) -> Result<Json<Vec<WorkspaceFileEntry>>, ApiError> {
    let project = state.store.get_project(&id)?;
    let root = PathBuf::from(&project.path);
    let q = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(25).clamp(1, 100);
    let hits = tokio::task::spawn_blocking(move || {
        star_workspace::files::search_workspace_files(&root, &q, limit)
    })
    .await
    .map_err(|e| ApiError::internal(format!("file search failed: {e}")))?;
    Ok(Json(hits))
}

async fn search_thread_files(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<FileSearchQuery>,
) -> Result<Json<Vec<WorkspaceFileEntry>>, ApiError> {
    let root = state
        .resolve_thread_cwd_checked(&id)
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .ok_or_else(|| ApiError::bad_request("Thread workspace directory not found"))?;
    let q = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(25).clamp(1, 100);
    let hits = tokio::task::spawn_blocking(move || {
        star_workspace::files::search_workspace_files(&root, &q, limit)
    })
    .await
    .map_err(|e| ApiError::internal(format!("file search failed: {e}")))?;
    Ok(Json(hits))
}

async fn rewind_thread(
    State(state): State<AppState>,
    Path(thread_id): Path<String>,
    Json(req): Json<RewindThreadRequest>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let checkpoint = state.store.get_checkpoint(&req.checkpoint_id)?;
    if checkpoint.thread_id != thread_id {
        return Err(ApiError::not_found("Checkpoint does not belong to thread"));
    }
    stop_thread_run(&state, &thread_id);

    if matches!(req.mode, RewindMode::CodeOnly | RewindMode::Both) {
        let git_ref = checkpoint
            .git_ref
            .as_deref()
            .ok_or_else(|| ApiError::bad_request("Checkpoint has no Git snapshot ref"))?;
        let cwd = state
            .resolve_thread_cwd_checked(&thread_id)
            .map_err(|e| ApiError::bad_request(e.to_string()))?
            .ok_or_else(|| ApiError::bad_request("Thread workspace directory not found"))?;
        star_workspace::rollback_checkpoint(&cwd, git_ref).await?;
    }

    if matches!(req.mode, RewindMode::ConversationOnly | RewindMode::Both) {
        let target_msg_id = checkpoint.message_id.clone().or_else(|| {
            state
                .store
                .list_messages(&thread_id)
                .ok()
                .and_then(|msgs| {
                    msgs.into_iter()
                        .rev()
                        .find(|m| m.run_id.as_deref() == Some(checkpoint.run_id.as_str()))
                        .map(|m| m.id)
                })
        });
        if let Some(mid) = target_msg_id {
            let _ = state.store.truncate_messages_after(&thread_id, &mid);
        }
    }

    state.broadcast(ServerEvent::ThreadRewound {
        thread_id: thread_id.clone(),
    });
    let mut detail = state.store.get_thread_detail(&thread_id)?;
    detail.todos = state.get_thread_todos(&thread_id);
    detail.queued_messages = state.list_queued_views(&thread_id);
    Ok(Json(detail))
}

async fn fork_thread(
    State(state): State<AppState>,
    Path(thread_id): Path<String>,
    Json(req): Json<ForkThreadRequest>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let detail = state
        .store
        .fork_thread_at_message(&thread_id, &req.message_id)?;
    state.broadcast(ServerEvent::ThreadUpdated {
        thread: detail.summary.clone(),
    });
    Ok(Json(detail))
}

#[derive(Debug, Deserialize, Default)]
struct HandoffRequest {
    #[serde(default)]
    goal: Option<String>,
}

async fn handoff_thread(
    State(state): State<AppState>,
    Path(thread_id): Path<String>,
    body: Option<Json<HandoffRequest>>,
) -> Result<Json<ThreadDetail>, ApiError> {
    let src = state.store.get_thread(&thread_id)?;
    let msgs = state.store.list_messages(&thread_id)?;
    let goal = body.and_then(|b| b.0.goal);
    let summary = star_providers::compaction::deterministic_fallback_summary(&msgs, goal.as_deref());
    let new_title = match goal.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(g) => {
            let mut s: String = g.chars().take(45).collect();
            if g.chars().count() > 45 {
                s.push_str("...");
            }
            s
        }
        None => format!("{} (handoff)", src.title),
    };
    let created = state.store.create_thread(&CreateThreadRequest {
        project_id: src.project_id.clone(),
        kind: src.kind,
        title: Some(new_title),
        model_selection: Some(src.model_selection.clone()),
        permission_mode: Some(src.permission_mode.clone()),
        create_worktree: Some(false),
    })?;
    let seed = ChatMessage {
        id: star_store::new_id(),
        thread_id: created.id.clone(),
        run_id: None,
        role: MessageRole::System,
        text: summary,
        reasoning: None,
        reasoning_ms: None,
        tool_steps: vec![],
        model_label: Some("Thread handoff".into()),
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        duration_ms: None,
        tokens_per_sec: None,
        attachments: vec![],
        parent_id: None,
        turn_mode: TurnMode::Normal,
        is_compaction: true,
        created_at: star_store::now_rfc3339(),
    };
    state.store.add_message(&seed)?;
    state.broadcast(ServerEvent::ThreadUpdated {
        thread: created.clone(),
    });
    let detail = state.store.get_thread_detail(&created.id)?;
    Ok(Json(detail))
}

async fn cancel_queued_message(
    State(state): State<AppState>,
    Path((thread_id, queue_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let removed = state.remove_queued_turn(&thread_id, &queue_id);
    Ok(Json(json!({ "ok": removed })))
}

#[derive(Debug, Deserialize)]
struct TrustQuery {
    path: String,
}

async fn get_workspace_trust(
    State(state): State<AppState>,
    Query(query): Query<TrustQuery>,
) -> Result<Json<WorkspaceTrustStatus>, ApiError> {
    let trusted = state.store.is_workspace_trusted(&query.path)?;
    let p = PathBuf::from(&query.path);
    let wi = tokio::task::spawn_blocking(move || {
        star_workspace::instructions::discover_workspace_instructions(
            &p,
            trusted,
            star_workspace::instructions::DEFAULT_MAX_RULE_BYTES,
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("trust inspection failed: {e}")))?;
    Ok(Json(WorkspaceTrustStatus {
        path: query.path,
        trusted,
        rule_files: wi.detected_rule_files,
        skill_count: wi.detected_project_skill_count,
    }))
}

async fn set_workspace_trust(
    State(state): State<AppState>,
    Json(req): Json<SetWorkspaceTrustRequest>,
) -> Result<Json<WorkspaceTrustStatus>, ApiError> {
    let paths = state.store.set_workspace_trusted(&req.path, req.trusted)?;
    state.broadcast(ServerEvent::TrustedWorkspacesUpdated { paths });
    let p = PathBuf::from(&req.path);
    let trusted = req.trusted;
    let wi = tokio::task::spawn_blocking(move || {
        star_workspace::instructions::discover_workspace_instructions(
            &p,
            trusted,
            star_workspace::instructions::DEFAULT_MAX_RULE_BYTES,
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("trust inspection failed: {e}")))?;
    Ok(Json(WorkspaceTrustStatus {
        path: req.path,
        trusted,
        rule_files: wi.detected_rule_files,
        skill_count: wi.detected_project_skill_count,
    }))
}

async fn stop_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let _ = state.store.get_thread(&id)?;
    stop_thread_run(&state, &id);
    Ok(Json(json!({ "ok": true })))
}

async fn settle_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ThreadSummary>, ApiError> {
    stop_thread_run(&state, &id);
    let summary = state.store.settle_thread(&id)?;
    state.broadcast(ServerEvent::ThreadUpdated {
        thread: summary.clone(),
    });
    Ok(Json(summary))
}

async fn rollback_checkpoint(
    State(state): State<AppState>,
    Path((thread_id, checkpoint_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let checkpoint = state.store.get_checkpoint(&checkpoint_id)?;
    if checkpoint.thread_id != thread_id {
        return Err(ApiError::not_found("Checkpoint does not belong to thread"));
    }
    let git_ref = checkpoint
        .git_ref
        .ok_or_else(|| ApiError::bad_request("Checkpoint has no Git snapshot ref"))?;
    let cwd = state
        .resolve_thread_cwd_checked(&thread_id)
        .map_err(|e| ApiError::bad_request(e.to_string()))?
        .ok_or_else(|| ApiError::bad_request("Thread workspace directory not found"))?;
    star_workspace::rollback_checkpoint(&cwd, &git_ref).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_thread_diff(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitWorkspaceDiff>, ApiError> {
    let _ = state.store.get_thread(&id)?;
    let cwd = match state.resolve_thread_cwd_checked(&id) {
        Ok(Some(p)) => p,
        Ok(None) | Err(_) => {
            return Ok(Json(GitWorkspaceDiff {
                branch: "missing".into(),
                is_git_repo: false,
                files: vec![],
                unified_diff: String::new(),
            }));
        }
    };
    let diff = star_workspace::inspect_diff(&cwd).await?;
    Ok(Json(diff))
}

async fn decide_approval(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ApprovalDecisionRequest>,
) -> Result<Json<ApprovalRequest>, ApiError> {
    let updated = state.resolve_approval(&id, req.approved)?;
    Ok(Json(updated))
}

async fn answer_question(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AnswerQuestionRequest>,
) -> Result<Json<Value>, ApiError> {
    state
        .resolve_question(&id, req)
        .map_err(|e| ApiError::not_found(e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

async fn list_providers(State(state): State<AppState>) -> Result<Json<Vec<ProviderView>>, ApiError> {
    Ok(Json(state.provider_views()?))
}

async fn upsert_provider(
    State(state): State<AppState>,
    Json(req): Json<UpsertProviderRequest>,
) -> Result<Json<ProviderView>, ApiError> {
    if req.name.trim().is_empty() {
        return Err(ApiError::bad_request("Provider name is required"));
    }
    let saved = state.store.upsert_provider(&req)?;
    let views = state.provider_views()?;
    let view = views
        .iter()
        .find(|v| v.id == saved.id)
        .cloned()
        .ok_or_else(|| ApiError::internal("Saved provider missing from registry view"))?;
    state.broadcast(ServerEvent::ProvidersUpdated { providers: views });
    if supports_cli_auth(&saved.kind) {
        let auth_state = state.clone();
        let pid = saved.id.clone();
        tokio::spawn(async move {
            let _ = auth_state.refresh_provider_auth(&pid).await;
        });
    }
    Ok(Json(view))
}

async fn delete_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.cancel_provider_login(&id);
    state.auth_flows.clear_for_provider(&id);
    if let Ok(mut map) = state.provider_auth.lock() {
        map.remove(&id);
    }
    star_providers::auth::cleanup_cli_profile(&id);
    state.store.delete_provider(&id)?;
    let providers = state.provider_views()?;
    state.broadcast(ServerEvent::ProvidersUpdated { providers });
    let q_state = state.clone();
    tokio::spawn(async move {
        q_state.refresh_provider_quotas(true).await;
    });
    Ok(Json(json!({ "ok": true })))
}

async fn test_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProbeResult>, ApiError> {
    let config = resolve_provider_for_run(&state, &id).await?;
    let result = ProviderRunner::probe_provider(&config).await;
    if supports_cli_auth(&config.kind) {
        let _ = state.refresh_provider_auth(&id).await;
    }
    Ok(Json(result))
}

#[derive(Deserialize)]
struct OAuthCallbackQuery {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

async fn oauth_callback_handler(
    State(state): State<AppState>,
    Query(q): Query<OAuthCallbackQuery>,
) -> Html<String> {
    let (ok, title, msg) = handle_oauth_callback(
        &state,
        q.state,
        q.code,
        q.error,
        q.error_description,
    )
    .await;
    Html(oauth_callback_html(ok, &title, &msg))
}

async fn start_provider_auth_v2(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<StartProviderAuthRequest>,
) -> Result<Json<AuthFlowSessionView>, ApiError> {
    let origin = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(|h| format!("http://{h}"))
        .unwrap_or_else(|| state.server_origin());
    let view = start_provider_auth(&state, &id, req, origin).await?;
    Ok(Json(view))
}

async fn complete_provider_auth_v2(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<CompleteProviderAuthRequest>,
) -> Result<Json<AuthFlowSessionView>, ApiError> {
    let view = complete_manual_auth_code(&state, &id, &req.session_id, &req.code).await?;
    Ok(Json(view))
}

async fn cancel_provider_auth_v2(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CancelProviderAuthRequest>>,
) -> Result<Json<Value>, ApiError> {
    let sid = body.and_then(|b| b.0.session_id);
    let cancelled = state.auth_flows.cancel(&state, &id, sid.as_deref());
    state.cancel_provider_login(&id);
    if let Ok(cfg) = state.store.get_provider(&id) {
        if supports_cli_auth(&cfg.kind) {
            let info = ProviderRunner::check_provider_auth(&cfg).await;
            state.set_provider_auth(&id, info);
            state.broadcast_providers();
        }
    }
    Ok(Json(json!({ "ok": true, "session": cancelled })))
}

async fn list_provider_accounts_handler(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ProviderAccountView>>, ApiError> {
    let views = state.provider_views()?;
    let accounts = views
        .into_iter()
        .find(|p| p.id == id)
        .map(|p| p.accounts)
        .ok_or_else(|| ApiError::not_found(format!("Provider '{id}' not found")))?;
    Ok(Json(accounts))
}

async fn activate_provider_account_handler(
    State(state): State<AppState>,
    Path((id, account_id)): Path<(String, String)>,
) -> Result<Json<ProviderAccountView>, ApiError> {
    let updated = state.store.set_active_provider_account(&id, &account_id)?;
    state.broadcast_providers();
    // Re-verify active account models in background without blocking switch.
    let bg_state = state.clone();
    let bg_pid = id.clone();
    let bg_aid = account_id.clone();
    tokio::spawn(async move {
        let _ = test_provider_account(&bg_state, &bg_pid, &bg_aid).await;
    });
    Ok(Json(updated))
}

async fn test_provider_account_handler(
    State(state): State<AppState>,
    Path((id, account_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let (ok, detail, account) = test_provider_account(&state, &id, &account_id).await?;
    Ok(Json(json!({
        "ok": ok,
        "detail": detail,
        "account": account,
    })))
}

async fn disconnect_provider_account_handler(
    State(state): State<AppState>,
    Path((id, account_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    disconnect_provider_account(&state, &id, &account_id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn refresh_provider_auth(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProviderAuthActionResult>, ApiError> {
    let config = state.store.get_provider(&id)?;
    if !supports_cli_auth(&config.kind) {
        return Ok(Json(ProviderAuthActionResult {
            ok: true,
            state: ProviderAuthState::NotApplicable,
            detail: "This provider does not use CLI account sign-in.".into(),
            account: None,
            auth_url: None,
        }));
    }
    let info = ProviderRunner::check_provider_auth(&config).await;
    let is_pending = state
        .active_logins
        .lock()
        .map(|m| m.contains_key(&id))
        .unwrap_or(false);
    if !is_pending || info.state == ProviderAuthState::SignedIn {
        if info.state == ProviderAuthState::SignedIn {
            state.cancel_provider_login(&id);
        }
        state.set_provider_auth(&id, info.clone());
        state.broadcast_providers();
    }
    Ok(Json(ProviderAuthActionResult {
        ok: info.state == ProviderAuthState::SignedIn,
        state: info.state,
        detail: info
            .detail
            .unwrap_or_else(|| "Checked authentication status.".into()),
        account: info.account,
        auth_url: info.auth_url,
    }))
}

fn pending_login_message(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::AntigravityCli => {
            "Browser opened — finish signing in with your Google account to connect your plan."
        }
        ProviderKind::ClaudeCli => {
            "Browser opened — finish signing in with your Anthropic account."
        }
        ProviderKind::CodexCli => {
            "Browser opened — finish signing in with your OpenAI account."
        }
        _ => "Browser opened — finish signing in to continue.",
    }
}

async fn start_provider_login(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProviderAuthActionResult>, ApiError> {
    let config = state.store.get_provider(&id)?;
    if !supports_cli_auth(&config.kind) {
        return Err(ApiError::bad_request(
            "This provider does not support CLI account sign-in",
        ));
    }

    let (seq, cancel_rx) = state.register_login(&id);
    let mut spawned = match ProviderRunner::spawn_provider_login(&config) {
        Ok(s) => s,
        Err(err) => {
            state.clear_login_if_current(&id, seq);
            return Err(ApiError::bad_request(format!("{err:#}")));
        }
    };

    // Wait briefly so we can detect an immediate exit or capture a printed OAuth URL.
    let deadline = tokio::time::Instant::now() + Duration::from_millis(750);
    while tokio::time::Instant::now() < deadline {
        if spawned.try_finished().is_some() || spawned.current_url().is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(60)).await;
    }

    if let Some(success) = spawned.try_finished() {
        state.clear_login_if_current(&id, seq);
        let output = star_providers::auth::strip_ansi(&spawned.collected_output());
        let info = ProviderRunner::check_provider_auth(&config).await;
        state.set_provider_auth(&id, info.clone());
        state.broadcast_providers();
        if success || info.state == ProviderAuthState::SignedIn {
            return Ok(Json(ProviderAuthActionResult {
                ok: true,
                state: info.state,
                detail: info.detail.unwrap_or_else(|| "Signed in.".into()),
                account: info.account,
                auth_url: None,
            }));
        }
        let detail = output
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        return Ok(Json(ProviderAuthActionResult {
            ok: false,
            state: info.state,
            detail: if detail.is_empty() {
                "Sign-in command exited before completing.".into()
            } else {
                detail
            },
            account: info.account,
            auth_url: None,
        }));
    }

    let pending_detail = pending_login_message(&config.kind).to_string();
    let initial_url = spawned.current_url();
    state.set_provider_auth(
        &id,
        ProviderAuthInfo {
            state: ProviderAuthState::Pending,
            account: None,
            detail: Some(pending_detail.clone()),
            auth_url: initial_url.clone(),
            ..Default::default()
        },
    );
    state.broadcast_providers();

    // Forward any OAuth URL that arrives after the initial 750ms window.
    let mut url_rx = spawned.url_rx.clone();
    let url_state = state.clone();
    let url_pid = id.clone();
    let url_detail = pending_detail.clone();
    tokio::spawn(async move {
        while url_rx.changed().await.is_ok() {
            if !url_state.is_login_current(&url_pid, seq) {
                break;
            }
            if let Some(url) = url_rx.borrow().clone() {
                url_state.set_provider_auth(
                    &url_pid,
                    ProviderAuthInfo {
                        state: ProviderAuthState::Pending,
                        account: None,
                        detail: Some(url_detail.clone()),
                        auth_url: Some(url),
                        ..Default::default()
                    },
                );
                url_state.broadcast_providers();
                break;
            }
        }
    });

    // Wait for browser sign-in completion in the background and refresh provider views live.
    let bg_state = state.clone();
    let bg_id = id.clone();
    let bg_cfg = config.clone();
    tokio::spawn(async move {
        let _completion = spawned.wait_with_cancel(cancel_rx).await;
        if bg_state.clear_login_if_current(&bg_id, seq) {
            let info = ProviderRunner::check_provider_auth(&bg_cfg).await;
            bg_state.set_provider_auth(&bg_id, info);
            bg_state.broadcast_providers();
        }
    });

    Ok(Json(ProviderAuthActionResult {
        ok: true,
        state: ProviderAuthState::Pending,
        detail: pending_detail,
        account: None,
        auth_url: initial_url,
    }))
}

async fn cancel_provider_login(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProviderAuthActionResult>, ApiError> {
    let config = state.store.get_provider(&id)?;
    state.cancel_provider_login(&id);
    let info = ProviderRunner::check_provider_auth(&config).await;
    state.set_provider_auth(&id, info.clone());
    state.broadcast_providers();
    Ok(Json(ProviderAuthActionResult {
        ok: true,
        state: info.state,
        detail: "Sign-in cancelled.".into(),
        account: info.account,
        auth_url: None,
    }))
}

async fn logout_provider(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProviderAuthActionResult>, ApiError> {
    let config = state.store.get_provider(&id)?;
    state.cancel_provider_login(&id);
    let res = ProviderRunner::logout_provider(&config).await;
    let info = ProviderRunner::check_provider_auth(&config).await;
    state.set_provider_auth(&id, info.clone());
    state.broadcast_providers();
    Ok(Json(ProviderAuthActionResult {
        ok: res.ok,
        state: info.state,
        detail: res.detail,
        account: info.account,
        auth_url: None,
    }))
}

async fn get_settings(State(state): State<AppState>) -> Result<Json<AppSettings>, ApiError> {
    Ok(Json(state.store.get_settings()?))
}

async fn save_settings(
    State(state): State<AppState>,
    Json(mut settings): Json<AppSettings>,
) -> Result<Json<AppSettings>, ApiError> {
    settings.background_opacity = settings.background_opacity.clamp(15, 100);
    settings.chat_font_size = settings.chat_font_size.clamp(13, 18);
    settings.terminal_font_size = settings.terminal_font_size.clamp(11, 18);
    settings.terminal_scrollback = settings.terminal_scrollback.clamp(500, 50_000);
    settings.ssh_default_timeout_secs = settings.ssh_default_timeout_secs.clamp(5, 900);
    if !matches!(settings.project_order.as_str(), "recent" | "name" | "created") {
        settings.project_order = "recent".into();
    }
    if !matches!(settings.send_key.as_str(), "enter" | "mod-enter") {
        settings.send_key = "enter".into();
    }
    if !matches!(settings.terminal_cursor_style.as_str(), "bar" | "block" | "underline") {
        settings.terminal_cursor_style = "bar".into();
    }
    if !matches!(settings.update_channel.as_str(), "stable" | "nightly") {
        settings.update_channel = "stable".into();
    }
    if !star_protocol::SUPPORTED_LOCALES.contains(&settings.locale.as_str()) {
        settings.locale = "en".into();
    }
    let ep = settings.telemetry_endpoint.trim().trim_end_matches('/').to_string();
    if ep.is_empty() || ep.starts_with("https://") || ep.starts_with("http://") {
        settings.telemetry_endpoint = ep;
    } else {
        return Err(ApiError::bad_request(
            "Telemetry endpoint must be empty or start with http:// or https://",
        ));
    }
    let saved = state.store.save_settings(&settings)?;
    state.broadcast(ServerEvent::SettingsUpdated {
        settings: saved.clone(),
    });
    Ok(Json(saved))
}

async fn open_explorer(
    Json(req): Json<OpenExplorerRequest>,
) -> Result<Json<Value>, ApiError> {
    let path = req
        .path
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    star_workspace::open_in_file_explorer(&path)?;
    Ok(Json(json!({ "ok": true })))
}

async fn pick_folder(
    Json(req): Json<PickFolderRequest>,
) -> Result<Json<Value>, ApiError> {
    let initial = req
        .initial_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let chosen = tokio::task::spawn_blocking(move || {
        star_workspace::pick_folder(initial.as_deref())
    })
    .await
    .map_err(|e| ApiError::internal(format!("folder picker task failed: {e}")))??;
    Ok(Json(json!({
        "path": chosen.map(|p| p.to_string_lossy().to_string())
    })))
}

async fn list_terminal_shells() -> Json<Vec<star_workspace::ShellInfo>> {
    Json(star_workspace::available_shells())
}

async fn run_terminal(
    State(state): State<AppState>,
    Json(req): Json<RunTerminalRequest>,
) -> Result<Json<Value>, ApiError> {
    if req.command.trim().is_empty() {
        return Err(ApiError::bad_request("Terminal command cannot be empty"));
    }
    spawn_terminal_task(state, req.session_id, req.cwd, req.command);
    Ok(Json(json!({ "ok": true })))
}

pub fn spawn_terminal_task(
    state: AppState,
    session_id: String,
    cwd: Option<String>,
    command: String,
) {
    tokio::spawn(async move {
        let (tx, mut rx) = mpsc::unbounded_channel::<star_workspace::TerminalEvent>();
        let state_fwd = state.clone();
        let fwd = tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                state_fwd.broadcast(ServerEvent::TerminalOutput {
                    session_id: ev.session_id,
                    chunk: ev.chunk,
                    exited: ev.exited,
                });
            }
        });

        let cwd_path = cwd.map(PathBuf::from);
        if let Err(err) =
            star_workspace::run_terminal_command(session_id.clone(), cwd_path.as_deref(), command, tx)
                .await
        {
            state.broadcast(ServerEvent::TerminalOutput {
                session_id,
                chunk: format!("error: {err}\n"),
                exited: Some(-1),
            });
        }
        let _ = fwd.await;
    });
}

const CUSTOM_BG_EXTS: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
    ("avif", "image/avif"),
];

fn ext_for_content_type(ct: &str) -> Option<&'static str> {
    let base = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match base.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/avif" => Some("avif"),
        _ => None,
    }
}

fn find_custom_bg(data_dir: &std::path::Path) -> Option<(PathBuf, &'static str)> {
    for (ext, mime) in CUSTOM_BG_EXTS {
        let p = data_dir.join(format!("custom-background.{ext}"));
        if p.is_file() {
            return Some((p, mime));
        }
    }
    None
}

async fn get_custom_background(State(state): State<AppState>) -> Result<Response, ApiError> {
    let Some((path, mime)) = find_custom_bg(&state.data_dir) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to read custom background: {e}")))?;
    let mut resp = Response::new(axum::body::Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    Ok(resp)
}

async fn upload_custom_background(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<AppSettings>, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("Image file is empty"));
    }
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ext = ext_for_content_type(ct).ok_or_else(|| {
        ApiError::bad_request("Unsupported image type. Use PNG, JPEG, WebP, GIF, or AVIF.")
    })?;

    tokio::fs::create_dir_all(&state.data_dir)
        .await
        .map_err(|e| ApiError::internal(format!("failed to create data dir: {e}")))?;
    for (old_ext, _) in CUSTOM_BG_EXTS {
        let old = state.data_dir.join(format!("custom-background.{old_ext}"));
        let _ = tokio::fs::remove_file(old).await;
    }

    let dest = state.data_dir.join(format!("custom-background.{ext}"));
    tokio::fs::write(&dest, &body)
        .await
        .map_err(|e| ApiError::internal(format!("failed to write custom background: {e}")))?;

    let version = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1);
    let mut settings = state.store.get_settings()?;
    settings.background_preset = "custom".into();
    settings.custom_background_version = Some(version);
    let saved = state.store.save_settings(&settings)?;
    state.broadcast(ServerEvent::SettingsUpdated {
        settings: saved.clone(),
    });
    Ok(Json(saved))
}

async fn delete_custom_background(
    State(state): State<AppState>,
) -> Result<Json<AppSettings>, ApiError> {
    for (ext, _) in CUSTOM_BG_EXTS {
        let p = state.data_dir.join(format!("custom-background.{ext}"));
        let _ = tokio::fs::remove_file(p).await;
    }
    let mut settings = state.store.get_settings()?;
    settings.custom_background_version = None;
    if settings.background_preset == "custom" {
        settings.background_preset = "none".into();
    }
    let saved = state.store.save_settings(&settings)?;
    state.broadcast(ServerEvent::SettingsUpdated {
        settings: saved.clone(),
    });
    Ok(Json(saved))
}

fn icon_ext_for_content_type(ct: &str) -> Option<&'static str> {
    let base = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match base.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/avif" => Some("avif"),
        "image/svg+xml" => Some("svg"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("ico"),
        _ => None,
    }
}

fn icon_mime_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "avif" => Some("image/avif"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

async fn upload_project_icon(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    if body.is_empty() {
        return Err(ApiError::bad_request("Icon image file is empty"));
    }
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ext = icon_ext_for_content_type(ct).ok_or_else(|| {
        ApiError::bad_request("Unsupported icon image type. Use PNG, JPEG, WebP, SVG, ICO, GIF, or AVIF.")
    })?;
    let dir = state.data_dir.join("project-icons");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::internal(format!("failed to create project-icons dir: {e}")))?;
    let file = format!("{}.{ext}", star_store::new_id());
    tokio::fs::write(dir.join(&file), &body)
        .await
        .map_err(|e| ApiError::internal(format!("failed to save project icon: {e}")))?;
    Ok(Json(json!({ "icon": format!("/api/projects/icons/{file}") })))
}

async fn get_project_icon(
    State(state): State<AppState>,
    Path(file): Path<String>,
) -> Result<Response, ApiError> {
    if file.is_empty()
        || file.contains("..")
        || file.contains('/')
        || file.contains('\\')
        || !file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApiError::bad_request("Invalid icon filename"));
    }
    let ext = std::path::Path::new(&file)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let Some(mime) = icon_mime_for_ext(&ext) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let path = state.data_dir.join("project-icons").join(&file);
    if !path.is_file() {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| ApiError::internal(format!("failed to read project icon: {e}")))?;
    let mut resp = Response::new(axum::body::Body::from(bytes));
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    Ok(resp)
}

// ───────────────────── Workspace Hub (Pull requests, Scheduled, Ideas, Skills, Connectors) ─────────────────────

#[derive(Debug, Deserialize, Default)]
struct PrQuery {
    #[serde(rename = "projectId")]
    project_id: Option<String>,
}

async fn list_workspace_prs(
    State(state): State<AppState>,
    Query(query): Query<PrQuery>,
) -> Result<Json<Vec<ProjectPullRequests>>, ApiError> {
    let mut projects = state.store.list_projects()?;
    if let Some(pid) = query.project_id.as_deref().filter(|s| !s.is_empty()) {
        projects.retain(|p| p.id == pid);
    }
    let mut handles = Vec::with_capacity(projects.len());
    for project in projects {
        handles.push(tokio::spawn(async move {
            star_workspace::inspect_project_prs(&project).await
        }));
    }
    let mut out = Vec::with_capacity(handles.len());
    for handle in handles {
        if let Ok(item) = handle.await {
            out.push(item);
        }
    }
    Ok(Json(out))
}

async fn list_scheduled(
    State(state): State<AppState>,
) -> Result<Json<Vec<ScheduledTask>>, ApiError> {
    Ok(Json(state.store.list_scheduled_tasks()?))
}

async fn create_scheduled(
    State(state): State<AppState>,
    Json(req): Json<CreateScheduledTaskRequest>,
) -> Result<Json<ScheduledTask>, ApiError> {
    let task = state
        .store
        .create_scheduled_task(&req)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(task))
}

async fn update_scheduled(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateScheduledTaskRequest>,
) -> Result<Json<ScheduledTask>, ApiError> {
    let task = state.store.update_scheduled_task(&id, &req)?;
    Ok(Json(task))
}

async fn delete_scheduled(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.store.delete_scheduled_task(&id)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn execute_scheduled_task(
    state: AppState,
    task_id: &str,
) -> Result<(ScheduledTask, String), ApiError> {
    let task = state.store.get_scheduled_task(task_id)?;
    let settings = state.store.get_settings()?;
    let selection = ModelSelection {
        provider_id: settings.default_provider_id.clone(),
        model_id: settings.default_model_id.clone(),
        effort: Some(settings.default_effort.clone()),
    };
    let project_id = task.project_id.clone().or_else(|| {
        state
            .store
            .list_projects()
            .ok()
            .and_then(|list| list.into_iter().next().map(|p| p.id))
    });
    let summary = state.store.create_thread(&CreateThreadRequest {
        project_id,
        kind: star_protocol::ThreadKind::Code,
        title: Some(format!("[Scheduled] {}", task.name)),
        model_selection: Some(selection.clone()),
        permission_mode: Some(settings.default_permission_mode.clone()),
        create_worktree: Some(false),
    })?;
    state.broadcast(ServerEvent::ThreadUpdated {
        thread: summary.clone(),
    });
    let thread_id = summary.id.clone();
    let updated = state
        .store
        .mark_scheduled_task_ran(task_id, Some(&thread_id))?;
    dispatch_user_message(
        state,
        thread_id.clone(),
        SendMessageRequest {
            text: task.prompt.clone(),
            model_selection: Some(selection),
            permission_mode: Some(settings.default_permission_mode),
            attachments: vec![],
            turn_mode: TurnMode::Normal,
            queue_if_running: false,
        },
    )
    .await?;
    Ok((updated, thread_id))
}

async fn run_scheduled_now(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (task, thread_id) = execute_scheduled_task(state, &id).await?;
    Ok(Json(json!({
        "task": task,
        "threadId": thread_id,
    })))
}

async fn list_ideas(State(state): State<AppState>) -> Result<Json<Vec<IdeaItem>>, ApiError> {
    Ok(Json(state.store.list_ideas()?))
}

async fn create_idea(
    State(state): State<AppState>,
    Json(req): Json<CreateIdeaRequest>,
) -> Result<Json<IdeaItem>, ApiError> {
    let idea = state
        .store
        .create_idea(&req)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(idea))
}

async fn update_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateIdeaRequest>,
) -> Result<Json<IdeaItem>, ApiError> {
    let idea = state.store.update_idea(&id, &req)?;
    Ok(Json(idea))
}

async fn delete_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.store.delete_idea(&id)?;
    Ok(Json(json!({ "ok": true })))
}

async fn list_skills(State(state): State<AppState>) -> Result<Json<Vec<SkillItem>>, ApiError> {
    let projects = state.store.list_projects()?;
    let data_dir = state.data_dir.clone();
    let skills = tokio::task::spawn_blocking(move || {
        star_workspace::discover_skills(&projects, &data_dir)
    })
    .await
    .map_err(|e| ApiError::internal(format!("skill scan task failed: {e}")))?;
    Ok(Json(skills))
}

async fn create_skill(
    State(state): State<AppState>,
    Json(req): Json<CreateSkillRequest>,
) -> Result<Json<SkillItem>, ApiError> {
    let project = match req.project_id.as_deref().filter(|s| !s.is_empty()) {
        Some(pid) => Some(state.store.get_project(pid)?),
        None => None,
    };
    let data_dir = state.data_dir.clone();
    let item = tokio::task::spawn_blocking(move || {
        star_workspace::create_skill(&req, project.as_ref(), &data_dir)
    })
    .await
    .map_err(|e| ApiError::internal(format!("skill create task failed: {e}")))?
    .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(item))
}

async fn delete_skill(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let projects = state.store.list_projects()?;
    let data_dir = state.data_dir.clone();
    let removed = tokio::task::spawn_blocking(move || {
        star_workspace::delete_skill_by_id(&id, &projects, &data_dir)
    })
    .await
    .map_err(|e| ApiError::internal(format!("skill delete task failed: {e}")))?
    .map_err(|e| ApiError::bad_request(e.to_string()))?;
    if !removed {
        return Err(ApiError::not_found("Skill not found"));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn list_connectors(
    State(state): State<AppState>,
) -> Result<Json<Vec<ConnectorItem>>, ApiError> {
    let mut items = state.store.list_connectors()?;
    let external =
        tokio::task::spawn_blocking(star_workspace::discover_external_connectors)
            .await
            .unwrap_or_default();
    items.extend(external);
    let statuses = state.mcp_pool.statuses().await;
    for item in &mut items {
        if let Some(rt) = statuses.get(&item.id) {
            item.status = rt.status.clone();
            item.tool_count = rt.tools.len() as u32;
            item.tool_names = rt.tools.iter().map(|t| t.raw_name.clone()).collect();
            item.status_detail = rt.detail.clone();
        } else {
            item.status = if item.enabled { "idle".into() } else { "disabled".into() };
        }
    }
    Ok(Json(items))
}

async fn refresh_connectors(
    State(state): State<AppState>,
) -> Result<Json<Vec<ConnectorItem>>, ApiError> {
    state.sync_mcp_connectors().await;
    list_connectors(State(state)).await
}

async fn upsert_connector(
    State(state): State<AppState>,
    Json(req): Json<UpsertConnectorRequest>,
) -> Result<Json<ConnectorItem>, ApiError> {
    let item = state
        .store
        .upsert_connector(&req)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    let bg = state.clone();
    tokio::spawn(async move {
        bg.sync_mcp_connectors().await;
    });
    Ok(Json(item))
}

async fn delete_connector(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.store.delete_connector(&id)?;
    let bg = state.clone();
    tokio::spawn(async move {
        bg.sync_mcp_connectors().await;
    });
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------------------ SSH hosts

async fn list_ssh_hosts(
    State(state): State<AppState>,
) -> Result<Json<Vec<SshHostView>>, ApiError> {
    Ok(Json(state.store.list_ssh_host_views()?))
}

async fn discover_ssh_hosts() -> Result<Json<Vec<SshConfigCandidate>>, ApiError> {
    let items = tokio::task::spawn_blocking(star_workspace::ssh::discover_ssh_config_hosts)
        .await
        .unwrap_or_default();
    Ok(Json(items))
}

async fn upsert_ssh_host(
    State(state): State<AppState>,
    Json(req): Json<UpsertSshHostRequest>,
) -> Result<Json<SshHostView>, ApiError> {
    let cfg = state
        .store
        .upsert_ssh_host(&req)
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    state.broadcast_ssh_hosts();
    Ok(Json(cfg.to_view()))
}

async fn delete_ssh_host(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    state.store.delete_ssh_host(&id)?;
    state.broadcast_ssh_hosts();
    Ok(Json(json!({ "ok": true })))
}

async fn test_ssh_host(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SshTestResult>, ApiError> {
    let host = state.store.get_ssh_host(&id)?;
    let result = star_workspace::ssh::test_connection(&host).await;
    if result.ok {
        let now = star_store::now_rfc3339();
        let _ = state.store.update_ssh_host_probe(
            &id,
            result.fingerprint.as_deref(),
            result.os.as_deref(),
            result.pkg_manager.as_deref(),
            Some(&now),
        );
        state.broadcast_ssh_hosts();
    }
    Ok(Json(result))
}

async fn reset_ssh_host_key(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SshHostView>, ApiError> {
    let cfg = state.store.reset_ssh_host_fingerprint(&id)?;
    state.broadcast_ssh_hosts();
    Ok(Json(cfg.to_view()))
}

async fn exec_ssh_host(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SshExecRequest>,
) -> Result<Json<SshExecResult>, ApiError> {
    let host = state.store.get_ssh_host(&id)?;
    let default_timeout = state
        .store
        .get_settings()
        .map(|s| s.ssh_default_timeout_secs)
        .unwrap_or(60);
    let timeout = Some(Duration::from_secs(
        req.timeout_secs.unwrap_or(default_timeout).clamp(1, 900),
    ));
    let (res, fp) = star_workspace::ssh::exec_command(
        &host,
        &req.command,
        req.cwd.as_deref(),
        req.use_sudo,
        timeout,
    )
    .await
    .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    let now = star_store::now_rfc3339();
    let _ = state
        .store
        .update_ssh_host_probe(&id, fp.as_deref(), None, None, Some(&now));
    state.broadcast_ssh_hosts();
    Ok(Json(res))
}

async fn install_ssh_host_packages(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SshInstallRequest>,
) -> Result<Json<SshExecResult>, ApiError> {
    let host = state.store.get_ssh_host(&id)?;
    let (res, fp) =
        star_workspace::ssh::install_packages(&host, &req.packages, req.update_index)
            .await
            .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    let now = star_store::now_rfc3339();
    let _ = state
        .store
        .update_ssh_host_probe(&id, fp.as_deref(), None, None, Some(&now));
    state.broadcast_ssh_hosts();
    Ok(Json(res))
}

// ───────────────────── Updates, Minimal Privacy Telemetry & Hidden Owner Portal ─────────────────────

#[derive(Debug, Deserialize, Default)]
struct UpdateCheckQuery {
    channel: Option<String>,
}

async fn check_updates(
    State(state): State<AppState>,
    Query(query): Query<UpdateCheckQuery>,
) -> Result<Json<UpdateCheckResult>, ApiError> {
    let settings = state.store.get_settings()?;
    let channel = query
        .channel
        .as_deref()
        .filter(|c| matches!(*c, "stable" | "nightly"))
        .unwrap_or(&settings.update_channel);
    let info = crate::updater::check_for_updates(
        state.runner.http_client(),
        &state.app_root,
        channel,
    )
    .await
    .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    state.set_latest_update(info.clone());
    if info.update_available {
        state.broadcast(ServerEvent::UpdateAvailable {
            update: info.clone(),
        });
    }
    Ok(Json(info))
}

async fn install_update(
    State(state): State<AppState>,
    Json(req): Json<InstallUpdateRequest>,
) -> Result<Json<InstallUpdateResult>, ApiError> {
    if !state.try_begin_update() {
        return Err(ApiError::bad_request(
            "An update installation is already in progress.",
        ));
    }
    let settings = match state.store.get_settings() {
        Ok(s) => s,
        Err(err) => {
            state.finish_update();
            return Err(err.into());
        }
    };
    let channel = req
        .channel
        .as_deref()
        .filter(|c| matches!(*c, "stable" | "nightly"))
        .unwrap_or(&settings.update_channel)
        .to_string();

    // Run installation in a detached Tokio task so even if the WebView/browser disconnects or
    // reloads mid-request, the binary + web/ swap and relaunch always run to completion.
    let task_state = state.clone();
    let handle = tokio::spawn(async move {
        let result = crate::updater::download_and_install_update(
            task_state.runner.http_client(),
            &task_state.app_root,
            &task_state.data_dir,
            &channel,
        )
        .await;
        match &result {
            // Keep `updating = true` when relaunching so `spawn_web_watcher` stays quiet
            // during the brief grace period before this process exits.
            Ok(res) if res.restarted => {}
            _ => task_state.finish_update(),
        }
        result
    });

    let res = handle
        .await
        .map_err(|e| {
            state.finish_update();
            ApiError::bad_request(format!("Update task aborted unexpectedly: {e}"))
        })?
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    Ok(Json(res))
}

async fn get_telemetry_preview(
    State(state): State<AppState>,
) -> Result<Json<TelemetryPreview>, ApiError> {
    let settings = state.store.get_settings()?;
    Ok(Json(crate::telemetry_client::preview(
        &state.data_dir,
        &settings,
    )))
}

async fn get_owner_config(
    State(state): State<AppState>,
) -> Result<Json<OwnerConfigView>, ApiError> {
    Ok(Json(
        state
            .store
            .get_owner_config_view(&crate::updater::github_repo())?,
    ))
}

async fn save_owner_config(
    State(state): State<AppState>,
    Json(req): Json<SaveOwnerConfigRequest>,
) -> Result<Json<OwnerConfigView>, ApiError> {
    let trimmed = req.server_url.trim().trim_end_matches('/').to_string();
    if !trimmed.is_empty()
        && !trimmed.starts_with("https://")
        && !trimmed.starts_with("http://")
    {
        return Err(ApiError::bad_request(
            "Owner telemetry server URL must start with https:// or http://",
        ));
    }
    let view = state.store.save_owner_config(
        &trimmed,
        req.admin_key.as_deref(),
        &crate::updater::github_repo(),
    )?;
    Ok(Json(view))
}

async fn clear_owner_config(
    State(state): State<AppState>,
) -> Result<Json<OwnerConfigView>, ApiError> {
    state.store.clear_owner_config()?;
    Ok(Json(
        state
            .store
            .get_owner_config_view(&crate::updater::github_repo())?,
    ))
}

#[derive(Debug, Deserialize, Default)]
struct OwnerStatsQuery {
    #[serde(rename = "skipGithub")]
    skip_github: Option<String>,
}

async fn get_owner_stats(
    State(state): State<AppState>,
    Query(query): Query<OwnerStatsQuery>,
) -> Result<Json<Value>, ApiError> {
    let repo = crate::updater::github_repo();
    let (server_url, admin_key) = state.store.get_owner_credentials()?;
    let skip_gh = query
        .skip_github
        .as_deref()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let gh_fut = async {
        if skip_gh {
            json!({ "repo": repo, "totalDownloads": 0, "stars": 0, "forks": 0, "openIssues": 0, "releases": [] })
        } else {
            crate::updater::fetch_github_owner_metrics(state.runner.http_client()).await
        }
    };

    let vps_fut = async {
        let Some(url) = server_url.as_deref().filter(|s| !s.is_empty()) else {
            return (false, None::<Value>, None::<String>);
        };
        let Some(key) = admin_key.as_deref().filter(|s| !s.is_empty()) else {
            return (
                false,
                None,
                Some("Admin key not saved yet — enter your OWNER_ADMIN_KEY to load VPS metrics.".into()),
            );
        };
        let endpoint = format!("{}/api/owner/overview", url.trim_end_matches('/'));
        match state
            .runner
            .http_client()
            .get(&endpoint)
            .bearer_auth(key)
            .timeout(Duration::from_secs(10))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                Ok(val) => (true, Some(val), None),
                Err(e) => (false, None, Some(format!("Invalid JSON from telemetry server: {e}"))),
            },
            Ok(resp) => {
                let code = resp.status().as_u16();
                let msg = if code == 401 || code == 403 {
                    "Unauthorized (HTTP 401): check that your Owner Admin Key matches OWNER_ADMIN_KEY on your VPS.".into()
                } else {
                    format!("Telemetry server returned HTTP {code}")
                };
                (false, None, Some(msg))
            }
            Err(e) => (
                false,
                None,
                Some(format!("Could not reach telemetry server: {e}")),
            ),
        }
    };

    let (github, (connected, telemetry, telemetry_error)) = tokio::join!(gh_fut, vps_fut);
    Ok(Json(json!({
        "repo": repo,
        "serverUrl": server_url,
        "connected": connected,
        "telemetry": telemetry,
        "telemetryError": telemetry_error,
        "github": github,
    })))
}

async fn get_subagent_transcript(
    Path(conversation_id): Path<String>,
) -> Result<Json<star_providers::subagent_transcript::ParsedSubagentTranscript>, ApiError> {
    if !star_providers::subagent_transcript::is_valid_conversation_id(&conversation_id) {
        return Err(ApiError::bad_request("Invalid subagent conversation ID"));
    }
    let cid = conversation_id.clone();
    let parsed = tokio::task::spawn_blocking(move || {
        star_providers::subagent_transcript::read_agy_child_transcript(&cid)
    })
    .await
    .map_err(|e| ApiError::internal(format!("transcript read failed: {e}")))?;
    match parsed {
        Some(p) => Ok(Json(p)),
        None => Err(ApiError::not_found("Subagent transcript not found")),
    }
}
