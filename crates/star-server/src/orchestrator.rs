use crate::error::ApiError;
use crate::state::{AppState, ServerApprovalGate};
use star_protocol::{
    ChatMessage, Checkpoint, MessageRole, PermissionMode, QueuedMessageView, SendMessageRequest,
    ServerEvent, ThreadKind, ThreadStatus, ToolStep, ToolStepStatus, TurnMode,
};
use star_providers::{AgentEvent, RunRequest};
use star_store::{ThreadUpdate, new_id, now_rfc3339};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{mpsc, watch};
use tracing::warn;

pub enum DispatchResult {
    Started {
        user_message: ChatMessage,
        run_id: String,
    },
    Queued {
        item: QueuedMessageView,
    },
}

/// Dispatch a user message on a thread, persist it, and stream the provider turn asynchronously.
/// When `req.queue_if_running` is true and a turn is already active, enqueues the message as a
/// follow-up instead of interrupting the active turn.
pub async fn dispatch_user_message(
    state: AppState,
    thread_id: String,
    req: SendMessageRequest,
) -> Result<DispatchResult, ApiError> {
    let text = req.text.trim().to_string();
    if text.is_empty() && req.attachments.is_empty() {
        return Err(ApiError::bad_request("Message text or attachment is required"));
    }

    // Fast path: queue follow-up while another turn is actively streaming on this thread.
    if req.queue_if_running {
        let is_running = state
            .active_runs
            .lock()
            .map(|r| r.contains_key(&thread_id))
            .unwrap_or(false);
        if is_running {
            let item = state.enqueue_turn(&thread_id, req);
            return Ok(DispatchResult::Queued { item });
        }
    }

    // Resolve model selection & provider credentials (including auto-refreshing OAuth tokens
    // from OS Credential Manager) BEFORE taking the synchronous `active_runs` lock.
    let initial_thread = state.store.get_thread(&thread_id)?;
    let is_chat = initial_thread.kind == ThreadKind::Chat;
    let requested_model_selection = req
        .model_selection
        .clone()
        .unwrap_or_else(|| initial_thread.model_selection.clone());
    let provider = crate::auth_manager::resolve_provider_for_run(
        &state,
        &requested_model_selection.provider_id,
    )
    .await?;

    let cwd_pre = if is_chat {
        None
    } else {
        state
            .resolve_thread_cwd_checked(&thread_id)
            .map_err(|e| ApiError::bad_request(e.to_string()))?
    };

    // Discover trust-gated workspace rules & skills outside the synchronous `active_runs` lock.
    let (workspace_instructions, skills) = if !is_chat {
        if let Some(ref dir) = cwd_pre {
            let dir_str = dir.to_string_lossy().to_string();
            let trusted = state.store.is_workspace_trusted(&dir_str).unwrap_or(false);
            let dir_bg = dir.clone();
            let projects = state.store.list_projects().unwrap_or_default();
            let data_dir = state.data_dir.clone();
            tokio::task::spawn_blocking(move || {
                let wi = star_workspace::instructions::discover_workspace_instructions(
                    &dir_bg,
                    trusted,
                    star_workspace::instructions::DEFAULT_MAX_RULE_BYTES,
                );
                let mut sk = star_workspace::discover_skills(&projects, &data_dir);
                if !trusted {
                    sk.retain(|s| s.scope != "project");
                }
                (Some(wi), sk)
            })
            .await
            .unwrap_or((None, Vec::new()))
        } else {
            (None, Vec::new())
        }
    } else {
        (None, Vec::new())
    };

    // Capture a pre-turn baseline checkpoint if this is the first turn in a Git repo and auto-checkpoints are on.
    let settings = state.store.get_settings().unwrap_or_default();
    let mut pre_turn_cp: Option<Checkpoint> = None;
    if !is_chat && settings.auto_checkpoints {
        if let Some(ref dir) = cwd_pre {
            let has_any_cp = state
                .store
                .list_checkpoints(&thread_id)
                .map(|v| !v.is_empty())
                .unwrap_or(true);
            if !has_any_cp {
                let cp_id = new_id();
                if let Ok(Some(git_ref)) = star_workspace::capture_checkpoint(dir, &cp_id).await {
                    pre_turn_cp = Some(Checkpoint {
                        id: cp_id,
                        thread_id: thread_id.clone(),
                        run_id: "baseline".into(),
                        label: "Before first turn".into(),
                        git_ref: Some(git_ref),
                        message_id: None,
                        created_at: now_rfc3339(),
                    });
                }
            }
        }
    }

    // Serialize the synchronous replacement with Stop and final status publication.
    let mut runs = state
        .active_runs
        .lock()
        .map_err(|_| ApiError::internal("Run registry unavailable"))?;
    let thread = state.store.get_thread(&thread_id)?;

    let model_selection = requested_model_selection;
    let permission_mode = if is_chat {
        PermissionMode::Supervised
    } else {
        req.permission_mode
            .unwrap_or_else(|| thread.permission_mode.clone())
    };
    let turn_mode = if is_chat {
        TurnMode::Normal
    } else {
        req.turn_mode.clone()
    };
    let attachments = req.attachments.clone();
    let cwd = cwd_pre.map(|p| p.to_string_lossy().to_string());

    let mut existing_messages = state.store.list_messages(&thread_id)?;
    cancel_previous(&state, &thread_id, runs.remove(&thread_id));
    let new_title = if existing_messages.is_empty()
        && (thread.title == "New thread"
            || thread.title == "New chat"
            || thread.title.trim().is_empty())
    {
        Some(derive_thread_title(&text))
    } else {
        None
    };

    // Automatic Context Epoch compaction when the active epoch exceeds 80% of the model's effective window.
    let context_window = provider
        .models
        .iter()
        .find(|m| m.id == model_selection.model_id)
        .and_then(|m| m.context_window);
    if star_providers::compaction::needs_compaction(&existing_messages, context_window) {
        if let Some((to_summarize, _tail)) =
            star_providers::compaction::split_for_compaction(&existing_messages, context_window)
        {
            let summary_text =
                star_providers::compaction::deterministic_fallback_summary(&to_summarize, None);
            let compact_msg = ChatMessage {
                id: new_id(),
                thread_id: thread_id.clone(),
                run_id: None,
                role: MessageRole::System,
                text: summary_text,
                reasoning: None,
                reasoning_ms: None,
                tool_steps: vec![],
                model_label: Some("Context compacted".into()),
                input_tokens: None,
                output_tokens: None,
                cost_usd: None,
                duration_ms: None,
                tokens_per_sec: None,
                attachments: vec![],
                parent_id: None,
                turn_mode: TurnMode::Normal,
                is_compaction: true,
                created_at: now_rfc3339(),
            };
            if let Ok(saved_compact) = state.store.add_message(&compact_msg) {
                state.broadcast(ServerEvent::MessageAdded {
                    thread_id: thread_id.clone(),
                    message: saved_compact.clone(),
                });
                existing_messages.push(saved_compact);
            }
        }
    }

    let run_id = new_id();
    let model_label = provider
        .models
        .iter()
        .find(|m| m.id == model_selection.model_id)
        .map(|m| m.label.clone())
        .unwrap_or_else(|| model_selection.model_id.clone());

    let now_ts = now_rfc3339();
    let user_draft = ChatMessage {
        id: new_id(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        role: MessageRole::User,
        text: text.clone(),
        reasoning: None,
        reasoning_ms: None,
        tool_steps: vec![],
        model_label: None,
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        duration_ms: None,
        tokens_per_sec: None,
        attachments: attachments.clone(),
        parent_id: existing_messages.last().map(|m| m.id.clone()),
        turn_mode: turn_mode.clone(),
        is_compaction: false,
        created_at: now_ts.clone(),
    };
    let assistant_draft = ChatMessage {
        id: new_id(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        role: MessageRole::Assistant,
        text: String::new(),
        reasoning: None,
        reasoning_ms: None,
        tool_steps: vec![],
        model_label: Some(model_label),
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        duration_ms: None,
        tokens_per_sec: None,
        attachments: vec![],
        parent_id: Some(user_draft.id.clone()),
        turn_mode: turn_mode.clone(),
        is_compaction: false,
        created_at: now_ts,
    };

    let (thread, user_msg, assistant_placeholder) = state.store.begin_turn(
        &thread_id,
        &ThreadUpdate {
            title: new_title,
            status: Some(ThreadStatus::Running),
            model_selection: Some(model_selection.clone()),
            permission_mode: Some(permission_mode.clone()),
            branch: None,
            worktree_path: None,
        },
        &user_draft,
        &assistant_draft,
    )?;

    if let Some(mut cp) = pre_turn_cp {
        cp.message_id = Some(user_msg.id.clone());
        if let Ok(saved_cp) = state.store.add_checkpoint(&cp) {
            state.broadcast(ServerEvent::CheckpointAdded { checkpoint: saved_cp });
        }
    }

    let live_msg = Arc::new(std::sync::Mutex::new(assistant_placeholder.clone()));
    state.set_live_message(&thread_id, live_msg.clone());

    state.broadcast(ServerEvent::MessageAdded {
        thread_id: thread_id.clone(),
        message: user_msg.clone(),
    });
    state.broadcast(ServerEvent::ThreadUpdated {
        thread: thread.clone(),
    });
    state.broadcast(ServerEvent::MessageAdded {
        thread_id: thread_id.clone(),
        message: assistant_placeholder.clone(),
    });

    let (cancel_tx, cancel_rx) = watch::channel(false);
    runs.insert(thread_id.clone(), cancel_tx);
    drop(runs);

    let mut history = existing_messages;
    history.push(user_msg.clone());

    let effective_prompt = if !is_chat {
        if let Some(rest) = text.strip_prefix("/subagent ") {
            let task = rest.trim();
            if task.is_empty() {
                text.clone()
            } else {
                format!(
                    "Delegate the following task to a subagent (using `spawn_subagent` or your subagent tool with a clear role title), then summarize the subagent's findings concisely for the user:\n\n{task}"
                )
            }
        } else {
            text.clone()
        }
    } else {
        text.clone()
    };

    let ssh_hosts = if !is_chat && settings.enable_ssh_tools {
        state.store.list_ssh_hosts().unwrap_or_default()
    } else {
        Vec::new()
    };
    // Always attach Star Code's loopback MCP endpoint so wrapped CLIs (`agy`, `claude`, `codex`,
    // `opencode`) can invoke `ask_question` (and SSH tools when enabled in Code mode).
    let ssh_mcp = Some(state.ssh_mcp_endpoint());
    let custom_instructions = {
        let trimmed = settings.custom_instructions.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    let run_req = RunRequest {
        thread_id: thread_id.clone(),
        run_id: run_id.clone(),
        cwd: cwd.clone(),
        provider,
        model_id: model_selection.model_id,
        effort: model_selection.effort,
        permission_mode,
        history,
        user_prompt: effective_prompt,
        ssh_hosts,
        ssh_mcp,
        subagent_depth: 0,
        read_only_tools: false,
        system_override: None,
        custom_instructions,
        attachments,
        turn_mode,
        workspace_instructions,
        mcp_pool: if is_chat {
            None
        } else {
            Some(state.mcp_pool.clone())
        },
        data_dir: Some(state.data_dir.clone()),
        skills,
        pure_chat: is_chat,
    };

    let state_bg = state.clone();
    let run_id_bg = run_id.clone();
    tokio::spawn(async move {
        execute_turn_task(
            state_bg,
            run_req,
            assistant_placeholder,
            live_msg,
            cancel_rx,
            cwd,
        )
        .await;
    });

    Ok(DispatchResult::Started {
        user_message: user_msg,
        run_id: run_id_bg,
    })
}

struct LiveMessageGuard {
    state: AppState,
    thread_id: String,
    message_id: String,
}

impl Drop for LiveMessageGuard {
    fn drop(&mut self) {
        self.state.clear_live_message(&self.thread_id, &self.message_id);
        self.state.cancel_questions_for_thread(&self.thread_id);
    }
}

async fn execute_turn_task(
    state: AppState,
    run_req: RunRequest,
    mut assistant_msg: ChatMessage,
    live_msg: Arc<std::sync::Mutex<ChatMessage>>,
    cancel_rx: watch::Receiver<bool>,
    cwd: Option<String>,
) {
    let thread_id = run_req.thread_id.clone();
    let run_id = run_req.run_id.clone();
    let _live_guard = LiveMessageGuard {
        state: state.clone(),
        thread_id: thread_id.clone(),
        message_id: assistant_msg.id.clone(),
    };

    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
    let gate = Arc::new(ServerApprovalGate::new(state.clone(), cancel_rx.clone()));
    let runner = state.runner.clone();
    let runner_cancel = cancel_rx.clone();

    let runner_handle = tokio::spawn(async move {
        let _ = runner.run_turn(run_req, ev_tx, gate, runner_cancel).await;
    });

    let turn_started = Instant::now();
    let mut first_output_at: Option<Instant> = None;
    let mut last_output_at: Option<Instant> = None;
    let mut reasoning_started: Option<Instant> = None;
    let mut final_error: Option<String> = None;
    let mut progress_seq: u64 = 0;
    let mut thought_seq: u64 = 0;
    let mut active_thought_id: Option<String> = None;
    let mut active_thought_buf = String::new();
    let mut active_thought_started: Option<Instant> = None;
    let mut active_thought_started_iso: Option<String> = None;
    let mut last_thought_broadcast = Instant::now();
    let mut pending_step_boundary = false;

    let finalize_thought = |assistant_msg: &mut ChatMessage,
                            live_msg: &Arc<std::sync::Mutex<ChatMessage>>,
                            thought_seq: &mut u64,
                            active_thought_id: &mut Option<String>,
                            active_thought_buf: &mut String,
                            active_thought_started: &mut Option<Instant>,
                            active_thought_started_iso: &mut Option<String>| {
        if let Some(step) = build_thought_step(
            active_thought_id,
            thought_seq,
            active_thought_buf,
            active_thought_started,
            active_thought_started_iso,
            true,
        ) {
            upsert_step_in_msg(assistant_msg, live_msg, step.clone());
            state.broadcast(ServerEvent::ToolStepUpdated {
                thread_id: thread_id.clone(),
                message_id: assistant_msg.id.clone(),
                step,
            });
        }
        *active_thought_id = None;
        active_thought_buf.clear();
        *active_thought_started = None;
        *active_thought_started_iso = None;
    };

    let mut subagent_tick = tokio::time::interval(std::time::Duration::from_millis(700));
    subagent_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        let ev = tokio::select! {
            biased;
            maybe_ev = ev_rx.recv() => {
                match maybe_ev {
                    Some(e) => e,
                    None => break,
                }
            }
            _ = subagent_tick.tick() => {
                if *cancel_rx.borrow() {
                    break;
                }
                refresh_live_agy_subagents(&mut assistant_msg, &live_msg, &state, &thread_id);
                continue;
            }
        };
        if *cancel_rx.borrow() {
            break;
        }
        match ev {
            AgentEvent::StepBoundary => {
                pending_step_boundary = true;
                finalize_thought(
                    &mut assistant_msg,
                    &live_msg,
                    &mut thought_seq,
                    &mut active_thought_id,
                    &mut active_thought_buf,
                    &mut active_thought_started,
                    &mut active_thought_started_iso,
                );
            }
            AgentEvent::TextDelta(delta) => {
                if delta.is_empty() {
                    continue;
                }
                finalize_thought(
                    &mut assistant_msg,
                    &live_msg,
                    &mut thought_seq,
                    &mut active_thought_id,
                    &mut active_thought_buf,
                    &mut active_thought_started,
                    &mut active_thought_started_iso,
                );
                if pending_step_boundary {
                    if delta.trim().is_empty() {
                        continue;
                    }
                    pending_step_boundary = false;
                    if let Some(progress_step) =
                        promote_intermediate_text(&mut assistant_msg, &live_msg, &mut progress_seq)
                    {
                        state.broadcast(ServerEvent::ToolStepUpdated {
                            thread_id: thread_id.clone(),
                            message_id: assistant_msg.id.clone(),
                            step: progress_step,
                        });
                        state.broadcast(ServerEvent::TextReplaced {
                            thread_id: thread_id.clone(),
                            message_id: assistant_msg.id.clone(),
                            text: String::new(),
                        });
                    }
                }
                let piece = if assistant_msg.text.is_empty() {
                    delta.trim_start_matches(['\r', '\n'])
                } else {
                    delta.as_str()
                };
                if piece.is_empty() {
                    continue;
                }
                let now = Instant::now();
                first_output_at.get_or_insert(now);
                last_output_at = Some(now);
                if let Some(started) = reasoning_started.take() {
                    assistant_msg.reasoning_ms = Some(started.elapsed().as_millis() as u64);
                }
                assistant_msg.text.push_str(piece);
                if let Ok(mut live) = live_msg.lock() {
                    live.text.push_str(piece);
                    live.reasoning_ms = assistant_msg.reasoning_ms;
                }
                state.broadcast(ServerEvent::TextDelta {
                    thread_id: thread_id.clone(),
                    message_id: assistant_msg.id.clone(),
                    delta: piece.to_string(),
                });
            }
            AgentEvent::ReasoningDelta(delta) => {
                // Strip repetitive "[redacted thinking]" placeholder tokens emitted by some proxies.
                let cleaned = strip_redacted_thinking(&delta);
                if cleaned.is_empty() {
                    let now = Instant::now();
                    if reasoning_started.is_none() {
                        reasoning_started = Some(now);
                    }
                    continue;
                }
                let now = Instant::now();
                first_output_at.get_or_insert(now);
                last_output_at = Some(now);
                if reasoning_started.is_none() {
                    reasoning_started = Some(now);
                }
                if active_thought_started.is_none() {
                    active_thought_started = Some(now);
                    active_thought_started_iso = Some(now_rfc3339());
                }
                active_thought_buf.push_str(&cleaned);
                let buf = assistant_msg.reasoning.get_or_insert_with(String::new);
                buf.push_str(&cleaned);
                if let Ok(mut live) = live_msg.lock() {
                    live.reasoning.get_or_insert_with(String::new).push_str(&cleaned);
                }
                // Stream a concise, clean brain-icon milestone row in real time (throttled to ~250ms)
                // once a readable phrase has formed.
                let ready = active_thought_buf.trim().len() >= 24 || active_thought_buf.contains('\n');
                if ready && (active_thought_id.is_none() || last_thought_broadcast.elapsed().as_millis() >= 250) {
                    if let Some(step) = build_thought_step(
                        &mut active_thought_id,
                        &mut thought_seq,
                        &active_thought_buf,
                        &active_thought_started,
                        &active_thought_started_iso,
                        false,
                    ) {
                        last_thought_broadcast = now;
                        upsert_step_in_msg(&mut assistant_msg, &live_msg, step.clone());
                        state.broadcast(ServerEvent::ToolStepUpdated {
                            thread_id: thread_id.clone(),
                            message_id: assistant_msg.id.clone(),
                            step,
                        });
                    }
                }
                state.broadcast(ServerEvent::ReasoningDelta {
                    thread_id: thread_id.clone(),
                    message_id: assistant_msg.id.clone(),
                    delta: cleaned,
                });
            }
            AgentEvent::ToolStep(mut step) => {
                pending_step_boundary = false;
                finalize_thought(
                    &mut assistant_msg,
                    &live_msg,
                    &mut thought_seq,
                    &mut active_thought_id,
                    &mut active_thought_buf,
                    &mut active_thought_started,
                    &mut active_thought_started_iso,
                );
                if let Some(progress_step) =
                    promote_intermediate_text(&mut assistant_msg, &live_msg, &mut progress_seq)
                {
                    state.broadcast(ServerEvent::ToolStepUpdated {
                        thread_id: thread_id.clone(),
                        message_id: assistant_msg.id.clone(),
                        step: progress_step,
                    });
                    state.broadcast(ServerEvent::TextReplaced {
                        thread_id: thread_id.clone(),
                        message_id: assistant_msg.id.clone(),
                        text: String::new(),
                    });
                }
                // Preserve started_at & rich subagent metadata across Running -> Completed/Failed upserts
                // and backfill duration_ms automatically when a CLI runner didn't supply one.
                if let Some(prev) = assistant_msg.tool_steps.iter().find(|s| s.id == step.id) {
                    if step.started_at.is_none() {
                        step.started_at = prev.started_at.clone();
                    }
                    if step.input.is_none() {
                        step.input = prev.input.clone();
                    }
                    match (&mut step.subagent, &prev.subagent) {
                        (None, Some(prev_sub)) => step.subagent = Some(prev_sub.clone()),
                        (Some(cur_sub), Some(prev_sub)) => {
                            if (cur_sub.role.is_empty() || cur_sub.role == "Subagent")
                                && !prev_sub.role.is_empty()
                                && prev_sub.role != "Subagent"
                            {
                                cur_sub.role = prev_sub.role.clone();
                                step.summary = prev_sub.role.clone();
                            }
                            if cur_sub.full_prompt.is_none() {
                                cur_sub.full_prompt = prev_sub.full_prompt.clone();
                            }
                            if cur_sub.prompt_preview.is_empty() {
                                cur_sub.prompt_preview = prev_sub.prompt_preview.clone();
                            }
                            if cur_sub.conversation_id.is_none() {
                                cur_sub.conversation_id = prev_sub.conversation_id.clone();
                            }
                            if cur_sub.entries.is_empty() && !prev_sub.entries.is_empty() {
                                cur_sub.entries = prev_sub.entries.clone();
                            }
                            if cur_sub.child_steps.is_empty() && !prev_sub.child_steps.is_empty() {
                                cur_sub.child_steps = prev_sub.child_steps.clone();
                                cur_sub.tool_count = cur_sub.tool_count.max(prev_sub.tool_count);
                            }
                            if cur_sub.model_label.is_none() {
                                cur_sub.model_id = prev_sub.model_id.clone();
                                cur_sub.model_label = prev_sub.model_label.clone();
                            }
                        }
                        _ => {}
                    }
                } else if step.started_at.is_none() && step.status == ToolStepStatus::Running {
                    step.started_at = Some(now_rfc3339());
                }
                if step.duration_ms.is_none() && step.status != ToolStepStatus::Running {
                    if let Some(ref ts) = step.started_at {
                        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts) {
                            let ms = (chrono::Utc::now() - dt.with_timezone(&chrono::Utc))
                                .num_milliseconds()
                                .max(1) as u64;
                            step.duration_ms = Some(ms);
                        }
                    }
                }
                upsert_step_in_msg(&mut assistant_msg, &live_msg, step.clone());
                state.broadcast(ServerEvent::ToolStepUpdated {
                    thread_id: thread_id.clone(),
                    message_id: assistant_msg.id.clone(),
                    step,
                });
            }
            AgentEvent::TodosUpdated(todos) => {
                state.set_thread_todos(&thread_id, todos);
            }
            AgentEvent::ApprovalNeeded(_req) => {
                // Handled authoritatively by ServerApprovalGate::request_approval.
            }
            AgentEvent::Usage {
                input_tokens,
                output_tokens,
                cost_usd,
            } => {
                if input_tokens.is_some() {
                    assistant_msg.input_tokens = input_tokens;
                }
                if output_tokens.is_some() {
                    assistant_msg.output_tokens = output_tokens;
                }
                if cost_usd.is_some() {
                    assistant_msg.cost_usd = cost_usd;
                }
            }
            AgentEvent::Done => break,
            AgentEvent::Error(err) => {
                final_error = Some(err);
                break;
            }
        }
    }

    if let Err(err) = runner_handle.await {
        final_error = Some(format!("Provider task failed: {err}"));
    }

    // Final sync of any CLI subagent transcripts so saved messages retain complete subagent chats.
    refresh_live_agy_subagents(&mut assistant_msg, &live_msg, &state, &thread_id);

    finalize_thought(
        &mut assistant_msg,
        &live_msg,
        &mut thought_seq,
        &mut active_thought_id,
        &mut active_thought_buf,
        &mut active_thought_started,
        &mut active_thought_started_iso,
    );

    if let Some(started) = reasoning_started.take() {
        assistant_msg.reasoning_ms = Some(started.elapsed().as_millis() as u64);
    }

    // If a turn completed cleanly right after a tool call without a subsequent text turn, restore
    // the last intermediate text update verbatim; never promote intermediate text on error/cancel.
    if final_error.is_none() && !*cancel_rx.borrow() {
        restore_last_progress_if_empty(&mut assistant_msg);
    }

    let total_elapsed = turn_started.elapsed();
    let total_ms = total_elapsed.as_millis().max(1) as u64;
    assistant_msg.duration_ms = Some(total_ms);
    assistant_msg.created_at = now_rfc3339();

    // Compute output throughput (tokens/sec): prefer real streaming span when deltas streamed
    // across >= 120ms, otherwise fall back to total turn time for single-chunk / CLI replies.
    let gen_secs = match (first_output_at, last_output_at) {
        (Some(first), Some(last)) if last.saturating_duration_since(first).as_millis() >= 120 => {
            last.saturating_duration_since(first).as_secs_f64()
        }
        _ => total_elapsed.as_secs_f64().max(0.05),
    };
    let effective_out_tokens: Option<f64> = match assistant_msg.output_tokens {
        Some(n) if n > 0 => Some(n as f64),
        _ => {
            let progress_chars: usize = assistant_msg
                .tool_steps
                .iter()
                .filter(|s| s.name == PROGRESS_STEP_NAME)
                .map(|s| s.output.as_deref().unwrap_or(&s.summary).chars().count())
                .sum();
            let chars = assistant_msg.text.chars().count()
                + progress_chars
                + assistant_msg.reasoning.as_deref().map(|r| r.chars().count()).unwrap_or(0);
            if chars > 0 {
                Some(((chars as f64) / 4.0).max(1.0))
            } else {
                None
            }
        }
    };
    if let Some(tokens) = effective_out_tokens {
        let tps = (tokens / gen_secs).clamp(0.1, 9999.9);
        assistant_msg.tokens_per_sec = Some((tps * 10.0).round() / 10.0);
    }

    // Persist final assistant message.
    if let Err(err) = state.store.update_message(&assistant_msg) {
        warn!("failed to persist assistant message: {err}");
        final_error = Some(format!("Could not save assistant response: {err}"));
    }

    if *cancel_rx.borrow() { return; }
    if let Some(err_msg) = final_error {
        let Ok(mut runs) = state.active_runs.lock() else { return };
        if *cancel_rx.borrow() { return; }
        runs.remove(&thread_id);
        if let Ok(declined) = state.store.decline_pending_approvals(&thread_id) {
            for approval in declined {
                state.broadcast(ServerEvent::ApprovalUpdated { approval });
            }
        }
        if let Ok(thread) = state
            .store
            .set_thread_status(&thread_id, ThreadStatus::Error)
        {
            state.broadcast(ServerEvent::ThreadUpdated { thread });
        }
        state.broadcast(ServerEvent::RunError {
            thread_id,
            run_id,
            error: err_msg,
        });
        return;
    }

    // Capture a non-intrusive hidden-ref Git checkpoint if enabled and inside a Git workspace.
    let mut checkpoint = None;
    let auto_checkpoints = state
        .store
        .get_settings()
        .map(|s| s.auto_checkpoints)
        .unwrap_or(true);
    if auto_checkpoints {
        if let Some(dir) = cwd {
            let cp_id = new_id();
            let existing_count = state
                .store
                .list_checkpoints(&thread_id)
                .map(|v| v.len())
                .unwrap_or(0);
            if let Ok(Some(git_ref)) =
                star_workspace::capture_checkpoint(std::path::Path::new(&dir), &cp_id).await
            {
                let cp = Checkpoint {
                    id: cp_id,
                    thread_id: thread_id.clone(),
                    run_id: run_id.clone(),
                    label: format!("Checkpoint {}", existing_count + 1),
                    git_ref: Some(git_ref),
                    message_id: Some(assistant_msg.id.clone()),
                    created_at: now_rfc3339(),
                };
                checkpoint = Some(cp);
            }
        }
    }

    let Ok(mut runs) = state.active_runs.lock() else { return };
    if *cancel_rx.borrow() { return; }
    runs.remove(&thread_id);
    if let Some(cp) = checkpoint {
        if let Ok(saved) = state.store.add_checkpoint(&cp) {
            state.broadcast(ServerEvent::CheckpointAdded { checkpoint: saved });
        }
    }
    if let Ok(thread) = state
        .store
        .set_thread_status(&thread_id, ThreadStatus::Idle)
    {
        state.broadcast(ServerEvent::ThreadUpdated { thread });
    }
    state.broadcast(ServerEvent::RunFinished {
        thread_id: thread_id.clone(),
        run_id,
        message: assistant_msg,
    });
    drop(runs);

    // Gently refresh live provider quotas after a completed turn so the Info Card stays current.
    let q_state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        q_state.refresh_provider_quotas(true).await;
    });

    // Drain the next queued follow-up message on this thread if any exist.
    if let Some(mut next) = state.pop_next_queued_turn(&thread_id) {
        next.req.queue_if_running = false;
        let fut = spawn_queued_dispatch(state.clone(), thread_id.clone(), next.req);
        tokio::spawn(fut);
    }
}

fn spawn_queued_dispatch(
    state: AppState,
    thread_id: String,
    req: SendMessageRequest,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
    Box::pin(async move {
        let _ = dispatch_user_message(state, thread_id, req).await;
    })
}

/// Cancel an active turn on `thread_id` and decline any pending approvals.
pub fn stop_thread_run(state: &AppState, thread_id: &str) {
    let Ok(mut runs) = state.active_runs.lock() else { return };
    cancel_previous(state, thread_id, runs.remove(thread_id));
    if let Ok(thread) = state.store.set_thread_status(thread_id, ThreadStatus::Idle) {
        state.broadcast(ServerEvent::ThreadUpdated { thread });
    }
}

fn cancel_previous(state: &AppState, thread_id: &str, sender: Option<watch::Sender<bool>>) {
    if let Some(cancel_tx) = sender {
        let _ = cancel_tx.send(true);
    }
    state.cancel_questions_for_thread(thread_id);
    if let Ok(declined) = state.store.decline_pending_approvals(thread_id) {
        for approval in declined {
            if let Ok(mut map) = state.pending_approvals.lock() {
                if let Some(tx) = map.remove(&approval.id) {
                    let _ = tx.send(false);
                }
            }
            state.broadcast(ServerEvent::ApprovalUpdated { approval });
        }
    }
}

pub(crate) const PROGRESS_STEP_NAME: &str = "__progress__";
pub(crate) const THOUGHT_STEP_NAME: &str = "__thought__";

fn upsert_step_in_msg(
    assistant_msg: &mut ChatMessage,
    live_msg: &Arc<std::sync::Mutex<ChatMessage>>,
    step: ToolStep,
) {
    if let Some(existing) = assistant_msg.tool_steps.iter_mut().find(|s| s.id == step.id) {
        *existing = step.clone();
    } else {
        assistant_msg.tool_steps.push(step.clone());
    }
    if let Ok(mut live) = live_msg.lock() {
        if let Some(existing) = live.tool_steps.iter_mut().find(|s| s.id == step.id) {
            *existing = step;
        } else {
            live.tool_steps.push(step);
        }
    }
}

fn build_thought_step(
    active_thought_id: &mut Option<String>,
    thought_seq: &mut u64,
    raw_buf: &str,
    started: &Option<Instant>,
    started_iso: &Option<String>,
    completed: bool,
) -> Option<ToolStep> {
    let trimmed = raw_buf.trim();
    if trimmed.is_empty() {
        return None;
    }
    let summary = summarize_thought(trimmed);
    if summary.is_empty() {
        return None;
    }
    let id = match active_thought_id {
        Some(existing) => existing.clone(),
        None => {
            *thought_seq += 1;
            let next = format!("thought-{}", *thought_seq);
            *active_thought_id = Some(next.clone());
            next
        }
    };
    let duration_ms = if completed {
        started.map(|s| s.elapsed().as_millis().max(1) as u64)
    } else {
        None
    };
    Some(ToolStep {
        id,
        name: THOUGHT_STEP_NAME.into(),
        summary,
        input: None,
        output: Some(trimmed.chars().take(12_000).collect()),
        status: if completed {
            ToolStepStatus::Completed
        } else {
            ToolStepStatus::Running
        },
        started_at: started_iso.clone(),
        duration_ms,
        subagent: None,
    })
}

/// Extract a crisp, readable 1-2 line thinking summary from raw model reasoning text.
fn summarize_thought(raw: &str) -> String {
    // Prefer an explicit bold heading (**Checking auth...**) if present on the first non-empty line,
    // otherwise take the first meaningful sentence/line cleanly stripped of markdown noise.
    let mut first_line = "";
    for line in raw.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        first_line = line;
        break;
    }
    if first_line.is_empty() {
        return String::new();
    }
    let mut clean = first_line
        .trim_start_matches(|c: char| matches!(c, '#' | '>' | '-' | '*' | '•' | ' '))
        .to_string();
    if let Some(rest) = strip_numbered_prefix(&clean) {
        clean = rest.to_string();
    }
    clean = clean.replace("**", "").replace("__", "").replace('`', "");
    let collapsed: String = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX_CHARS: usize = 150;
    if collapsed.chars().count() > MAX_CHARS {
        let truncated: String = collapsed.chars().take(MAX_CHARS - 1).collect();
        if let Some(space) = truncated.rfind(' ') {
            if space >= MAX_CHARS / 2 {
                return format!("{}…", truncated[..space].trim_end());
            }
        }
        return format!("{}…", truncated.trim_end());
    }
    collapsed
}

/// Poll local Antigravity CLI (`agy`) subagent transcripts so background subagent rows
/// show real role names, live status, thinking, tool calls, and reports in real time.
fn refresh_live_agy_subagents(
    assistant_msg: &mut ChatMessage,
    live_msg: &Arc<std::sync::Mutex<ChatMessage>>,
    state: &AppState,
    thread_id: &str,
) {
    let mut updated_steps: Vec<ToolStep> = Vec::new();
    for step in &mut assistant_msg.tool_steps {
        let Some(ref mut sub) = step.subagent else {
            continue;
        };
        let mut changed = false;

        // 1. If we don't yet have the child conversationId (or role is still generic "Subagent"),
        //    inspect the tagged parentConversationId + stepIndex from the parent transcript.
        if sub.conversation_id.is_none() || sub.role.is_empty() || sub.role == "Subagent" {
            if let Some(raw_in) = step.input.as_deref() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(raw_in) {
                    if let (Some(parent_cid), Some(step_idx)) = (
                        v.get("parentConversationId").and_then(|x| x.as_str()),
                        v.get("stepIndex").and_then(|x| x.as_u64()),
                    ) {
                        if let Some(pinfo) = star_providers::subagent_transcript::read_agy_parent_subagent(
                            parent_cid, step_idx,
                        ) {
                            if !pinfo.role.is_empty() && pinfo.role != sub.role {
                                sub.role = pinfo.role.clone();
                                step.summary = pinfo.role;
                                changed = true;
                            }
                            if !pinfo.agent_type.is_empty() && pinfo.agent_type != sub.agent_type {
                                sub.agent_type = pinfo.agent_type;
                                changed = true;
                            }
                            if !pinfo.prompt.is_empty() && sub.full_prompt.is_none() {
                                let preview: String = pinfo
                                    .prompt
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .chars()
                                    .take(180)
                                    .collect();
                                sub.prompt_preview = preview;
                                sub.full_prompt = Some(pinfo.prompt.clone());
                                if sub.entries.is_empty() {
                                    sub.entries.push(star_protocol::SubagentChatEntry {
                                        kind: "prompt".into(),
                                        title: "Task".into(),
                                        text: pinfo.prompt,
                                        ..Default::default()
                                    });
                                }
                                changed = true;
                            }
                            if pinfo.model.is_some() && sub.model_label.is_none() {
                                sub.model_id = pinfo.model.clone();
                                sub.model_label = pinfo.model;
                                changed = true;
                            }
                            if pinfo.child_conversation_id.is_some()
                                && sub.conversation_id != pinfo.child_conversation_id
                            {
                                sub.conversation_id = pinfo.child_conversation_id;
                                changed = true;
                            }
                        }
                    }
                }
            }
        }

        // 2. If we have a child conversationId, parse its live `transcript.jsonl`.
        if let Some(child_cid) = sub.conversation_id.clone() {
            if let Some(parsed) =
                star_providers::subagent_transcript::read_agy_child_transcript(&child_cid)
            {
                if star_providers::subagent_transcript::apply_transcript_to_step(step, &parsed) {
                    changed = true;
                }
            }
        }

        if changed {
            updated_steps.push(step.clone());
        }
    }

    if !updated_steps.is_empty() {
        if let Ok(mut live) = live_msg.lock() {
            live.tool_steps = assistant_msg.tool_steps.clone();
        }
        for step in updated_steps {
            state.broadcast(ServerEvent::ToolStepUpdated {
                thread_id: thread_id.to_string(),
                message_id: assistant_msg.id.clone(),
                step,
            });
        }
    }
}

fn promote_intermediate_text(
    assistant_msg: &mut ChatMessage,
    live_msg: &Arc<std::sync::Mutex<ChatMessage>>,
    progress_seq: &mut u64,
) -> Option<ToolStep> {
    let trimmed = assistant_msg.text.trim();
    if trimmed.is_empty() {
        if !assistant_msg.text.is_empty() {
            assistant_msg.text.clear();
            if let Ok(mut live) = live_msg.lock() {
                live.text.clear();
            }
        }
        return None;
    }
    let full_text = trimmed.to_string();
    let summary = summarize_progress(&full_text);
    *progress_seq += 1;
    let step = ToolStep {
        id: format!("progress-{}", *progress_seq),
        name: PROGRESS_STEP_NAME.into(),
        summary,
        input: None,
        output: Some(full_text),
        status: ToolStepStatus::Completed,
        started_at: None,
        duration_ms: None,
        subagent: None,
    };
    assistant_msg.text.clear();
    assistant_msg.tool_steps.push(step.clone());
    if let Ok(mut live) = live_msg.lock() {
        live.text.clear();
        live.tool_steps.push(step.clone());
    }
    Some(step)
}

fn restore_last_progress_if_empty(assistant_msg: &mut ChatMessage) {
    if !assistant_msg.text.trim().is_empty() {
        return;
    }
    if let Some(pos) = assistant_msg
        .tool_steps
        .iter()
        .rposition(|s| s.name == PROGRESS_STEP_NAME)
    {
        let step = assistant_msg.tool_steps.remove(pos);
        assistant_msg.text = step.output.unwrap_or(step.summary);
    }
}

fn summarize_progress(raw: &str) -> String {
    let mut lines = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("```"));
    let first = lines.next().unwrap_or("");
    let has_more = lines.next().is_some();

    let mut clean = first
        .trim_start_matches(|c: char| matches!(c, '#' | '>' | '-' | '*' | '•' | ' '))
        .to_string();
    // Strip leading numbered-list prefix like "1. " or "2) ".
    if let Some(rest) = strip_numbered_prefix(&clean) {
        clean = rest.to_string();
    }
    clean = clean.replace("**", "").replace("__", "").replace('`', "");
    let collapsed: String = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = if has_more {
        collapsed.trim_end_matches(':').trim().to_string()
    } else {
        collapsed
    };
    const MAX_CHARS: usize = 140;
    if out.chars().count() > MAX_CHARS {
        let truncated: String = out.chars().take(MAX_CHARS - 1).collect();
        if let Some(space) = truncated.rfind(' ') {
            if space >= MAX_CHARS / 2 {
                out = format!("{}…", truncated[..space].trim_end());
                return out;
            }
        }
        out = format!("{}…", truncated.trim_end());
    }
    out
}

fn strip_numbered_prefix(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i + 1 < bytes.len() && (bytes[i] == b'.' || bytes[i] == b')') && bytes[i + 1] == b' '
    {
        Some(s[i + 2..].trim_start())
    } else {
        None
    }
}

fn strip_redacted_thinking(input: &str) -> String {
    let mut out = input.to_string();
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(pos) = lower.find("[redacted thinking]") else {
            break;
        };
        out.replace_range(pos..pos + "[redacted thinking]".len(), "");
    }
    out
}

fn derive_thread_title(prompt: &str) -> String {
    let first_line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("New thread");
    let chars: Vec<char> = first_line.chars().collect();
    if chars.len() <= 48 {
        first_line.to_string()
    } else {
        let mut s: String = chars.into_iter().take(45).collect();
        s.push_str("...");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_msg() -> ChatMessage {
        ChatMessage {
            id: "m1".into(),
            thread_id: "t1".into(),
            run_id: Some("r1".into()),
            role: MessageRole::Assistant,
            text: String::new(),
            reasoning: None,
            reasoning_ms: None,
            tool_steps: Vec::new(),
            model_label: Some("Test".into()),
            input_tokens: None,
            output_tokens: None,
            cost_usd: None,
            duration_ms: None,
            tokens_per_sec: None,
            attachments: vec![],
            parent_id: None,
            turn_mode: TurnMode::Normal,
            is_compaction: false,
            created_at: now_rfc3339(),
        }
    }

    #[test]
    fn intermediate_updates_stay_separate_and_final_answer_is_verbatim() {
        let mut msg = blank_msg();
        let live = Arc::new(std::sync::Mutex::new(msg.clone()));
        let mut seq = 0;

        msg.text.push_str("I'll check SSH tooling first.");
        live.lock().unwrap().text.push_str("I'll check SSH tooling first.");
        let p1 = promote_intermediate_text(&mut msg, &live, &mut seq).expect("first progress");
        assert_eq!(p1.id, "progress-1");
        assert_eq!(p1.name, PROGRESS_STEP_NAME);
        assert_eq!(p1.summary, "I'll check SSH tooling first.");
        assert!(msg.text.is_empty());
        assert!(live.lock().unwrap().text.is_empty());

        msg.tool_steps.push(ToolStep {
            id: "call_1".into(),
            name: "run_command".into(),
            summary: "where ssh".into(),
            input: None,
            output: Some("C:\\Windows\\System32\\OpenSSH\\ssh.exe".into()),
            status: ToolStepStatus::Completed,
            started_at: None,
            duration_ms: None,
            subagent: None,
        });

        msg.text.push_str("Confirmed the root cause. Two fingerprints:\n- **Stored:** `SHA256:abc`\n- Server: `SHA256:def`");
        let p2 = promote_intermediate_text(&mut msg, &live, &mut seq).expect("second progress");
        assert_eq!(p2.id, "progress-2");
        assert_eq!(p2.summary, "Confirmed the root cause. Two fingerprints");
        assert!(p2.output.as_deref().unwrap().contains("SHA256:def"));
        assert!(msg.text.is_empty());

        let final_answer = "Fixed the stale host key.\n\n- Removed old entry\n- Verified `ssh root@203.0.113.10`";
        msg.text.push_str(final_answer);
        restore_last_progress_if_empty(&mut msg);

        assert_eq!(msg.text, final_answer);
        assert_eq!(msg.tool_steps.len(), 3);
        assert_eq!(msg.tool_steps[0].id, "progress-1");
        assert_eq!(msg.tool_steps[1].id, "call_1");
        assert_eq!(msg.tool_steps[2].id, "progress-2");
    }

    #[test]
    fn empty_final_text_restores_last_progress_entry() {
        let mut msg = blank_msg();
        let live = Arc::new(std::sync::Mutex::new(msg.clone()));
        let mut seq = 0;

        msg.text.push_str("Updated `main.rs` and verified the build.");
        promote_intermediate_text(&mut msg, &live, &mut seq).unwrap();
        assert!(msg.text.is_empty());

        restore_last_progress_if_empty(&mut msg);
        assert_eq!(msg.text, "Updated `main.rs` and verified the build.");
        assert!(msg.tool_steps.is_empty());
    }

    #[test]
    fn thought_milestone_summarizes_cleanly_and_strips_markdown() {
        let mut id = None;
        let mut seq = 0;
        let step = build_thought_step(
            &mut id,
            &mut seq,
            "**Auditing provider auth flow**\nLet me inspect `auth.rs` and `routes.rs` carefully.",
            &Some(Instant::now()),
            &Some(now_rfc3339()),
            true,
        )
        .expect("thought step");
        assert_eq!(step.name, THOUGHT_STEP_NAME);
        assert_eq!(step.summary, "Auditing provider auth flow");
        assert_eq!(step.status, ToolStepStatus::Completed);
        assert!(step.output.as_deref().unwrap().contains("auth.rs"));
    }
}
