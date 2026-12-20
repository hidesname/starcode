use super::*;
use std::sync::Arc;

fn store() -> StarStore {
    StarStore::in_memory().expect("in-memory store")
}

fn project(s: &StarStore) -> Project {
    s.create_project(&CreateProjectRequest { name: "Star Code".into(), path: "C:/dev/star".into(), icon: None })
        .unwrap()
}

fn thread(s: &StarStore, project_id: Option<String>) -> ThreadSummary {
    s.create_thread(&CreateThreadRequest {
        project_id,
        kind: ThreadKind::Code,
        title: Some("Fix bug".into()),
        model_selection: None,
        permission_mode: None,
        create_worktree: None,
    })
    .unwrap()
}

fn msg(thread_id: &str, role: MessageRole, text: &str) -> ChatMessage {
    ChatMessage {
        id: String::new(),
        thread_id: thread_id.into(),
        run_id: None,
        role,
        text: text.into(),
        reasoning: None,
        reasoning_ms: None,
        tool_steps: vec![],
        model_label: None,
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        duration_ms: None,
        tokens_per_sec: None,
        attachments: vec![],
        parent_id: None,
        turn_mode: TurnMode::Normal,
        is_compaction: false,
        created_at: String::new(),
    }
}

fn upsert(id: Option<&str>, name: &str, key: Option<&str>) -> UpsertProviderRequest {
    UpsertProviderRequest {
        id: id.map(str::to_string),
        name: name.into(),
        kind: ProviderKind::OpenaiCompatible,
        enabled: true,
        base_url: Some("https://api.example.com/v1".into()),
        api_key: key.map(str::to_string),
        command: None,
        args: vec![],
        headers: None,
        models: vec![],
    }
}

#[test]
fn fresh_store_starts_without_auto_seeded_providers() {
    let s = store();
    assert!(s.list_providers().unwrap().is_empty());

    // Preset definitions remain available via default_providers() helper.
    let presets = default_providers();
    assert!(presets.iter().any(|p| p.id == "claude-cli"));
    assert!(presets.iter().any(|p| p.id == "antigravity-cli"));
    assert!(presets.iter().any(|p| p.id == "openrouter"));
}

#[test]
fn file_store_persists_and_uses_wal() {
    let dir = std::env::temp_dir().join(format!("star-store-test-{}", new_id()));
    let path = dir.join("nested").join("star.db");
    {
        let s = StarStore::open(&path).unwrap();
        let mode: String = s.conn().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let fk: i64 = s.conn().query_row("PRAGMA foreign_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(fk, 1);
        project(&s);
        s.upsert_provider(&UpsertProviderRequest {
            id: Some("my-openrouter".into()),
            name: "OpenRouter".into(),
            kind: ProviderKind::OpenaiCompatible,
            enabled: true,
            base_url: Some("https://openrouter.ai/api/v1".into()),
            api_key: None,
            command: None,
            args: vec![],
            headers: None,
            models: vec![],
        })
        .unwrap();
    }
    {
        let s = StarStore::open(&path).unwrap();
        assert_eq!(s.list_projects().unwrap().len(), 1);
        // Only the explicitly added provider is persisted across restarts.
        let provs = s.list_providers().unwrap();
        assert_eq!(provs.len(), 1);
        assert_eq!(provs[0].id, "my-openrouter");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_crud_and_scripts() {
    let s = store();
    let p = project(&s);
    assert_eq!(p.badge, "SC");
    assert_eq!(s.get_project(&p.id).unwrap().name, "Star Code");
    let p2 = s
        .add_project_script(&p.id, &AddProjectScriptRequest { name: "Test".into(), command: "cargo test".into() })
        .unwrap();
    assert_eq!(p2.scripts.len(), 1);
    assert_eq!(s.get_project(&p.id).unwrap().scripts[0].command, "cargo test");
    assert!(s
        .add_project_script(&p.id, &AddProjectScriptRequest { name: "x".into(), command: "  ".into() })
        .is_err());

    // Name defaults to folder name, and icons round-trip on create + update.
    let p3 = s.create_project(&CreateProjectRequest { name: " ".into(), path: "/home/me/web-app".into(), icon: Some("ti:code".into()) }).unwrap();
    assert_eq!(p3.name, "web-app");
    assert_eq!(p3.badge, "WA");
    assert_eq!(p3.icon.as_deref(), Some("ti:code"));
    let p3_upd = s.update_project(&p3.id, &UpdateProjectRequest {
        name: Some("Web Studio".into()),
        path: None,
        icon: Some("ti:sparkles|#529bff".into()),
    }).unwrap();
    assert_eq!(p3_upd.name, "Web Studio");
    assert_eq!(p3_upd.badge, "WS");
    assert_eq!(p3_upd.icon.as_deref(), Some("ti:sparkles|#529bff"));
    assert!(s.create_project(&CreateProjectRequest { name: "x".into(), path: "".into(), icon: None }).is_err());

    assert_eq!(s.list_projects().unwrap().len(), 2);
    s.delete_project(&p.id).unwrap();
    assert!(is_not_found(&s.get_project(&p.id).unwrap_err()));
    assert!(is_not_found(&s.delete_project(&p.id).unwrap_err()));
}

#[test]
fn badges() {
    assert_eq!(project_badge("star"), "ST");
    assert_eq!(project_badge("my cool app"), "MC");
    assert_eq!(project_badge("---"), "PR");
}

#[test]
fn thread_defaults_come_from_settings() {
    let s = store();
    let mut settings = AppSettings::default();
    settings.default_provider_id = "ollama".into();
    settings.default_model_id = "llama3.3".into();
    settings.default_permission_mode = PermissionMode::AutoAcceptEdits;
    s.save_settings(&settings).unwrap();
    let t = thread(&s, None);
    assert_eq!(t.model_selection.provider_id, "ollama");
    assert_eq!(t.model_selection.model_id, "llama3.3");
    assert_eq!(t.model_selection.effort.as_deref(), Some("High"));
    assert_eq!(t.permission_mode, PermissionMode::AutoAcceptEdits);
    assert_eq!(t.status, ThreadStatus::Idle);
    assert_eq!(t.title, "Fix bug");
    assert_eq!(t.pending_approvals, 0);

    let untitled = s
        .create_thread(&CreateThreadRequest {
            project_id: None,
            kind: ThreadKind::Code,
            title: None,
            model_selection: Some(ModelSelection {
                provider_id: "codex-cli".into(),
                model_id: "gpt-5.4".into(),
                effort: None,
            }),
            permission_mode: Some(PermissionMode::FullAccess),
            create_worktree: Some(false),
        })
        .unwrap();
    assert_eq!(untitled.title, "New thread");
    assert_eq!(untitled.kind, ThreadKind::Code);
    assert_eq!(untitled.model_selection.provider_id, "codex-cli");
    assert_eq!(untitled.permission_mode, PermissionMode::FullAccess);

    let p = project(&s);
    let chat = s
        .create_thread(&CreateThreadRequest {
            project_id: Some(p.id.clone()),
            kind: ThreadKind::Chat,
            title: None,
            model_selection: None,
            permission_mode: None,
            create_worktree: Some(true),
        })
        .unwrap();
    assert_eq!(chat.kind, ThreadKind::Chat);
    assert_eq!(chat.project_id, None, "chat threads must never bind to a code project");
    assert_eq!(chat.title, "New chat");

    let m = s.add_message(&msg(&chat.id, MessageRole::User, "Hello chat")).unwrap();
    let forked = s.fork_thread_at_message(&chat.id, &m.id).unwrap();
    assert_eq!(forked.summary.kind, ThreadKind::Chat, "forking a chat thread must preserve Chat kind");
    assert_eq!(forked.summary.project_id, None);
}

#[test]
fn thread_requires_existing_project() {
    let s = store();
    let err = s
        .create_thread(&CreateThreadRequest {
            project_id: Some("nope".into()),
            kind: ThreadKind::Code,
            title: None,
            model_selection: None,
            permission_mode: None,
            create_worktree: None,
        })
        .unwrap_err();
    assert!(is_not_found(&err));
}

#[test]
fn thread_update_settle_delete() {
    let s = store();
    let p = project(&s);
    let t = thread(&s, Some(p.id.clone()));
    let updated = s
        .update_thread(
            &t.id,
            &ThreadUpdate {
                title: Some("Renamed".into()),
                status: Some(ThreadStatus::Running),
                model_selection: Some(ModelSelection {
                    provider_id: "anthropic".into(),
                    model_id: "claude-opus-4-1-20250805".into(),
                    effort: Some("Max".into()),
                }),
                permission_mode: Some(PermissionMode::FullAccess),
                branch: Some("star/fix-bug".into()),
                worktree_path: Some("C:/wt/fix-bug".into()),
            },
        )
        .unwrap();
    assert_eq!(updated.title, "Renamed");
    assert_eq!(updated.status, ThreadStatus::Running);
    assert_eq!(updated.model_selection.effort.as_deref(), Some("Max"));
    assert_eq!(updated.permission_mode, PermissionMode::FullAccess);
    assert_eq!(updated.branch.as_deref(), Some("star/fix-bug"));
    assert_eq!(updated.worktree_path.as_deref(), Some("C:/wt/fix-bug"));
    assert_eq!(updated.project_id.as_deref(), Some(p.id.as_str()));

    // Partial update leaves the rest alone.
    let u2 = s.update_thread(&t.id, &ThreadUpdate { title: Some("Again".into()), ..Default::default() }).unwrap();
    assert_eq!(u2.status, ThreadStatus::Running);
    assert_eq!(u2.title, "Again");

    assert_eq!(s.settle_thread(&t.id).unwrap().status, ThreadStatus::Settled);
    assert!(is_not_found(&s.update_thread("missing", &ThreadUpdate::default()).unwrap_err()));

    s.delete_thread(&t.id).unwrap();
    assert!(is_not_found(&s.get_thread(&t.id).unwrap_err()));
    assert!(is_not_found(&s.delete_thread(&t.id).unwrap_err()));
}

#[test]
fn threads_listed_most_recent_first() {
    let s = store();
    let a = thread(&s, None);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let b = thread(&s, None);
    assert_eq!(s.list_threads().unwrap()[0].id, b.id);
    std::thread::sleep(std::time::Duration::from_millis(5));
    s.add_message(&msg(&a.id, MessageRole::User, "bump")).unwrap();
    assert_eq!(s.list_threads().unwrap()[0].id, a.id);
}

#[test]
fn messages_roundtrip_and_update() {
    let s = store();
    let t = thread(&s, None);
    let user = s.add_message(&msg(&t.id, MessageRole::User, "hello")).unwrap();
    assert!(!user.id.is_empty());
    assert!(!user.created_at.is_empty());
    let mut asst = s.add_message(&msg(&t.id, MessageRole::Assistant, "")).unwrap();
    asst.text = "hi there".into();
    asst.reasoning = Some("thinking...".into());
    asst.reasoning_ms = Some(1234);
    asst.run_id = Some("run-1".into());
    asst.tool_steps = vec![ToolStep {
        id: "s1".into(),
        name: "run_command".into(),
        summary: "cargo test".into(),
        input: Some("{\"command\":\"cargo test\"}".into()),
        output: Some("ok".into()),
        status: star_protocol::ToolStepStatus::Completed,
        started_at: None,
        duration_ms: None,
        subagent: None,
    }];
    asst.input_tokens = Some(100);
    asst.output_tokens = Some(50);
    asst.cost_usd = Some(0.0123);
    asst.duration_ms = Some(2150);
    asst.tokens_per_sec = Some(46.5);
    asst.model_label = Some("Claude".into());
    let saved = s.update_message(&asst).unwrap();
    assert_eq!(saved.text, "hi there");
    assert_eq!(saved.tool_steps.len(), 1);
    assert_eq!(saved.tool_steps[0].status, star_protocol::ToolStepStatus::Completed);
    assert_eq!(saved.reasoning_ms, Some(1234));
    assert_eq!(saved.cost_usd, Some(0.0123));
    assert_eq!(saved.duration_ms, Some(2150));
    assert_eq!(saved.tokens_per_sec, Some(46.5));

    let all = s.list_messages(&t.id).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].role, MessageRole::User);
    assert_eq!(all[1].text, "hi there");

    let mut ghost = asst.clone();
    ghost.id = "ghost".into();
    assert!(is_not_found(&s.update_message(&ghost).unwrap_err()));
    assert!(is_not_found(&s.add_message(&msg("no-thread", MessageRole::User, "x")).unwrap_err()));
}

#[test]
fn approvals_lifecycle_and_pending_count() {
    let s = store();
    let t = thread(&s, None);
    let a = s
        .create_approval(&ApprovalRequest {
            id: String::new(),
            thread_id: t.id.clone(),
            run_id: "run-1".into(),
            title: "Run command".into(),
            command: "rm -rf build".into(),
            detail: Some("cwd: C:/dev".into()),
            state: ApprovalState::Pending,
            created_at: String::new(),
        })
        .unwrap();
    let b = s
        .create_approval(&ApprovalRequest {
            id: "fixed-id".into(),
            thread_id: t.id.clone(),
            run_id: "run-1".into(),
            title: "Write file".into(),
            command: "src/main.rs".into(),
            detail: None,
            state: ApprovalState::Pending,
            created_at: String::new(),
        })
        .unwrap();
    assert_eq!(b.id, "fixed-id");
    assert_eq!(s.get_thread(&t.id).unwrap().pending_approvals, 2);
    assert_eq!(s.get_approval(&a.id).unwrap().command, "rm -rf build");

    let approved = s.update_approval_state(&a.id, ApprovalState::Approved).unwrap();
    assert_eq!(approved.state, ApprovalState::Approved);
    assert_eq!(s.get_thread(&t.id).unwrap().pending_approvals, 1);

    let declined = s.decline_pending_approvals(&t.id).unwrap();
    assert_eq!(declined.len(), 1);
    assert_eq!(declined[0].state, ApprovalState::Declined);
    assert_eq!(s.get_thread(&t.id).unwrap().pending_approvals, 0);
    assert_eq!(s.list_approvals(&t.id).unwrap().len(), 2);
    assert!(is_not_found(&s.update_approval_state("nope", ApprovalState::Approved).unwrap_err()));

    // FK enforcement.
    assert!(s
        .create_approval(&ApprovalRequest {
            id: String::new(),
            thread_id: "missing".into(),
            run_id: "r".into(),
            title: "t".into(),
            command: "c".into(),
            detail: None,
            state: ApprovalState::Pending,
            created_at: String::new(),
        })
        .is_err());
}

#[test]
fn checkpoints_and_thread_detail_and_cascade() {
    let s = store();
    let p = project(&s);
    let t = thread(&s, Some(p.id.clone()));
    s.add_message(&msg(&t.id, MessageRole::User, "do it")).unwrap();
    let c = s
        .add_checkpoint(&Checkpoint {
            id: String::new(),
            thread_id: t.id.clone(),
            run_id: "run-1".into(),
            label: "Before run".into(),
            git_ref: Some("abc123".into()),
            message_id: None,
            created_at: String::new(),
        })
        .unwrap();
    assert_eq!(s.get_checkpoint(&c.id).unwrap().git_ref.as_deref(), Some("abc123"));
    assert_eq!(s.list_checkpoints(&t.id).unwrap().len(), 1);

    let detail = s.get_thread_detail(&t.id).unwrap();
    assert_eq!(detail.summary.id, t.id);
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.checkpoints.len(), 1);
    assert!(detail.approvals.is_empty());

    // Deleting the project cascades to its threads and their children.
    s.delete_project(&p.id).unwrap();
    assert!(is_not_found(&s.get_thread(&t.id).unwrap_err()));
    assert!(s.list_messages(&t.id).unwrap().is_empty());
    assert!(is_not_found(&s.get_checkpoint(&c.id).unwrap_err()));
}

#[test]
fn upsert_provider_create_update_preserves_key() {
    let s = store();
    let created = s.upsert_provider(&upsert(None, "My Groq", Some("  sk-secret  "))).unwrap();
    assert_eq!(created.id, "my-groq");
    assert_eq!(created.api_key.as_deref(), Some("sk-secret"));
    assert!(created.capabilities.tools);

    // Same name again without id -> de-duplicated id.
    let dup = s.upsert_provider(&upsert(None, "My Groq", None)).unwrap();
    assert_eq!(dup.id, "my-groq-2");
    assert_eq!(dup.api_key, None);

    // Update with None keeps key.
    let mut req = upsert(Some("my-groq"), "Groq", None);
    req.enabled = false;
    let u = s.upsert_provider(&req).unwrap();
    assert_eq!(u.name, "Groq");
    assert!(!u.enabled);
    assert_eq!(u.api_key.as_deref(), Some("sk-secret"));

    // Update with empty / whitespace keeps key.
    let u = s.upsert_provider(&upsert(Some("my-groq"), "Groq", Some("   "))).unwrap();
    assert_eq!(u.api_key.as_deref(), Some("sk-secret"));

    // Update with new key replaces it.
    let u = s.upsert_provider(&upsert(Some("my-groq"), "Groq", Some("sk-new"))).unwrap();
    assert_eq!(u.api_key.as_deref(), Some("sk-new"));

    // Adding an explicit provider id (openrouter) with a key, then updating preserves its slot.
    let mut or = upsert(Some("openrouter"), "OpenRouter", Some("or-key"));
    or.base_url = Some("https://openrouter.ai/api/v1".into());
    let u = s.upsert_provider(&or).unwrap();
    assert!(u.enabled);
    assert_eq!(u.api_key.as_deref(), Some("or-key"));
    let slot = s.list_providers().unwrap().iter().position(|p| p.id == "openrouter").unwrap();

    // Unknown explicit id creates with that id.
    let u = s.upsert_provider(&upsert(Some("custom-x"), "Custom X", None)).unwrap();
    assert_eq!(u.id, "custom-x");
    assert_eq!(s.list_providers().unwrap().last().unwrap().id, "custom-x");

    // Re-updating openrouter keeps its original slot.
    let mut or2 = upsert(Some("openrouter"), "OpenRouter Pro", None);
    or2.base_url = Some("https://openrouter.ai/api/v1".into());
    let u2 = s.upsert_provider(&or2).unwrap();
    assert_eq!(u2.api_key.as_deref(), Some("or-key"));
    assert_eq!(s.list_providers().unwrap()[slot].id, "openrouter");

    assert!(s.upsert_provider(&upsert(None, "  ", None)).is_err());

    s.delete_provider("my-groq").unwrap();
    assert!(is_not_found(&s.get_provider("my-groq").unwrap_err()));
    assert!(is_not_found(&s.delete_provider("my-groq").unwrap_err()));
}

#[test]
fn upsert_provider_roundtrips_json_fields() {
    let s = store();
    let mut req = upsert(None, "ACP Agent", None);
    req.kind = ProviderKind::AcpStdio;
    req.base_url = None;
    req.command = Some("gemini".into());
    req.args = vec!["--experimental-acp".into()];
    req.headers = Some(BTreeMap::from([("X-Env".into(), "1".into())]));
    req.models = vec![model("m1", "Model 1", Some(1000), &["Low"], Some("Low"))];
    let p = s.upsert_provider(&req).unwrap();
    assert_eq!(p.kind, ProviderKind::AcpStdio);
    assert_eq!(p.args, vec!["--experimental-acp".to_string()]);
    assert_eq!(p.headers.get("X-Env").map(String::as_str), Some("1"));
    assert_eq!(p.models[0].context_window, Some(1000));
    assert!(p.capabilities.supports_approval);

    // Updating without headers (None) preserves previously stored custom headers.
    let mut toggle = upsert(Some(&p.id), "ACP Agent", None);
    toggle.kind = ProviderKind::AcpStdio;
    toggle.enabled = false;
    toggle.headers = None;
    let updated = s.upsert_provider(&toggle).unwrap();
    assert_eq!(updated.headers.get("X-Env").map(String::as_str), Some("1"));
}

#[test]
fn settings_default_and_save() {
    let s = store();
    let d = s.get_settings().unwrap();
    assert_eq!(d.default_provider_id, "");
    assert_eq!(d.default_model_id, "");
    let mut changed = d.clone();
    changed.reduced_motion = true;
    changed.default_effort = "Low".into();
    let saved = s.save_settings(&changed).unwrap();
    assert!(saved.reduced_motion);
    assert_eq!(s.get_settings().unwrap().default_effort, "Low");
    changed.show_host_telemetry = false;
    s.save_settings(&changed).unwrap();
    assert!(!s.get_settings().unwrap().show_host_telemetry);
}

#[test]
fn store_is_shareable_across_threads() {
    let s = Arc::new(store());
    let t = thread(&s, None);
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let s = s.clone();
            let tid = t.id.clone();
            std::thread::spawn(move || {
                for j in 0..10 {
                    s.add_message(&msg(&tid, MessageRole::User, &format!("{i}-{j}"))).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let msgs = s.list_messages(&t.id).unwrap();
    assert_eq!(msgs.len(), 80);
    let mut ids: Vec<_> = msgs.iter().map(|m| m.id.clone()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 80);
}

#[test]
fn ssh_hosts_crud_redaction_and_secret_preservation() {
    let s = store();
    let created = s
        .upsert_ssh_host(&UpsertSshHostRequest {
            id: None,
            name: "Prod VPS".into(),
            host: "203.0.113.10".into(),
            port: 22,
            username: "root".into(),
            auth_kind: SshAuthKind::Password,
            private_key_path: None,
            passphrase: None,
            password: Some("super-secret-pw".into()),
            default_path: Some("/root".into()),
            notes: "Main box".into(),
        })
        .unwrap();
    assert_eq!(created.password.as_deref(), Some("super-secret-pw"));

    // Client-safe view must never expose raw password.
    let view = created.to_view();
    let view_json = serde_json::to_string(&view).unwrap();
    assert!(!view_json.contains("super-secret-pw"));
    assert!(view.has_password);
    assert!(!view.has_passphrase);

    // Flexible lookup by name, IP, or user@host.
    assert_eq!(s.find_ssh_host("prod vps").unwrap().unwrap().id, created.id);
    assert_eq!(s.find_ssh_host("root@203.0.113.10").unwrap().unwrap().id, created.id);

    // Updating without passing password preserves the stored password.
    let edited = s
        .upsert_ssh_host(&UpsertSshHostRequest {
            id: Some(created.id.clone()),
            name: "Prod VPS 2".into(),
            host: "203.0.113.10".into(),
            port: 22,
            username: "root".into(),
            auth_kind: SshAuthKind::Password,
            private_key_path: None,
            passphrase: None,
            password: None,
            default_path: Some("/var/www".into()),
            notes: "Updated".into(),
        })
        .unwrap();
    assert_eq!(edited.password.as_deref(), Some("super-secret-pw"));

    // Probe updates fingerprint & OS; reset clears fingerprint.
    let probed = s
        .update_ssh_host_probe(&created.id, Some("SHA256:abc"), Some("Ubuntu 24.04"), Some("apt"), Some("2026-12-19T12:00:00Z"))
        .unwrap();
    assert_eq!(probed.host_fingerprint.as_deref(), Some("SHA256:abc"));
    assert_eq!(probed.last_pkg_manager.as_deref(), Some("apt"));
    let reset = s.reset_ssh_host_fingerprint(&created.id).unwrap();
    assert_eq!(reset.host_fingerprint, None);

    s.delete_ssh_host(&created.id).unwrap();
    assert!(s.list_ssh_hosts().unwrap().is_empty());
}

#[test]
fn enum_strings_match_protocol() {
    assert_eq!(enum_str(&ThreadStatus::WaitingApproval).unwrap(), "waiting-approval");
    assert_eq!(enum_str(&ProviderKind::OpenaiCompatible).unwrap(), "openai-compatible");
    assert_eq!(enum_str(&PermissionMode::AutoAcceptEdits).unwrap(), "auto-accept-edits");
    assert_eq!(enum_parse::<ApprovalState>("declined"), Some(ApprovalState::Declined));
}

#[test]
fn extended_settings_round_trip_and_legacy_compat() {
    let legacy_json = r#"{
        "defaultProviderId": "codex-cli",
        "defaultModelId": "gpt-5.4",
        "defaultEffort": "Medium",
        "defaultPermissionMode": "full-access",
        "reducedMotion": true,
        "showHostTelemetry": false
    }"#;
    let parsed: AppSettings = serde_json::from_str(legacy_json).expect("legacy settings deserialize");
    assert_eq!(parsed.default_provider_id, "codex-cli");
    assert!(parsed.reduced_motion);
    assert!(!parsed.show_host_telemetry);
    assert!(parsed.in_app_notifications);
    assert!(parsed.working_section);
    assert!(parsed.blur_emails);
    assert!(parsed.auto_checkpoints);
    assert!(parsed.enable_ssh_tools);
    assert_eq!(parsed.chat_font_size, 15);
    assert_eq!(parsed.terminal_font_size, 13);
    assert_eq!(parsed.send_key, "enter");
    assert_eq!(parsed.locale, "en");
    assert_eq!(parsed.ssh_default_timeout_secs, 60);
    assert_eq!(parsed.sidebar_nav_items.len(), 6);

    let s = store();
    let mut next = s.get_settings().unwrap();
    next.project_order = "name".into();
    next.send_key = "mod-enter".into();
    next.compact_density = true;
    next.auto_checkpoints = false;
    next.enable_ssh_tools = false;
    next.custom_instructions = "Prefer concise Rust".into();
    next.sidebar_nav_items = vec!["prs".into(), "ssh".into()];
    let saved = s.save_settings(&next).unwrap();
    assert_eq!(saved.project_order, "name");
    assert_eq!(saved.send_key, "mod-enter");
    assert!(saved.compact_density);
    assert!(!saved.auto_checkpoints);
    assert!(!saved.enable_ssh_tools);
    assert_eq!(saved.custom_instructions, "Prefer concise Rust");
    assert_eq!(saved.sidebar_nav_items, vec!["prs", "ssh"]);
    assert_eq!(saved.locale, "en");
}

#[test]
fn settings_locale_round_trip() {
    let s = store();
    assert_eq!(s.get_settings().unwrap().locale, "en");

    let mut next = s.get_settings().unwrap();
    next.locale = "ar".into();
    let saved = s.save_settings(&next).unwrap();
    assert_eq!(saved.locale, "ar");

    let reloaded = s.get_settings().unwrap();
    assert_eq!(reloaded.locale, "ar");
    assert!(star_protocol::SUPPORTED_LOCALES.contains(&reloaded.locale.as_str()));
}

#[test]
fn trusted_workspaces_attachments_rewind_and_fork() {
    let s = store();
    assert!(!s.is_workspace_trusted("C:/dev/star").unwrap());
    let list = s.set_workspace_trusted("C:\\dev\\star\\", true).unwrap();
    assert_eq!(list.len(), 1);
    assert!(s.is_workspace_trusted("C:/dev/star").unwrap());
    let list2 = s.set_workspace_trusted("C:/dev/star", false).unwrap();
    assert!(list2.is_empty());
    assert!(!s.is_workspace_trusted("C:/dev/star").unwrap());

    let t = thread(&s, None);
    let mut m1 = msg(&t.id, MessageRole::User, "first");
    m1.attachments = vec![MessageAttachment::Image {
        mime_type: "image/png".into(),
        data_base64: "AAAA".into(),
        name: Some("screen.png".into()),
    }];
    m1.turn_mode = TurnMode::Plan;
    let m1 = s.add_message(&m1).unwrap();
    let m2 = s.add_message(&msg(&t.id, MessageRole::Assistant, "plan reply")).unwrap();
    let m3 = s.add_message(&msg(&t.id, MessageRole::User, "execute")).unwrap();
    let _m4 = s.add_message(&msg(&t.id, MessageRole::Assistant, "done")).unwrap();

    // Verify attachments & turn_mode persisted.
    let loaded_m1 = s.get_message(&m1.id).unwrap();
    assert_eq!(loaded_m1.attachments.len(), 1);
    assert_eq!(loaded_m1.turn_mode, TurnMode::Plan);

    // Fork at m2: new thread has 2 messages, original still has 4.
    let forked = s.fork_thread_at_message(&t.id, &m2.id).unwrap();
    assert_ne!(forked.summary.id, t.id);
    assert!(forked.summary.title.ends_with("(fork)"));
    assert_eq!(forked.messages.len(), 2);
    assert_eq!(forked.messages[0].attachments.len(), 1);
    assert_eq!(s.list_messages(&t.id).unwrap().len(), 4);

    // Truncate original thread after m2 removes m3 and m4.
    let removed = s.truncate_messages_after(&t.id, &m2.id).unwrap();
    assert_eq!(removed, 2);
    let remaining = s.list_messages(&t.id).unwrap();
    assert_eq!(remaining.len(), 2);
    assert!(is_not_found(&s.get_message(&m3.id).unwrap_err()));
}
