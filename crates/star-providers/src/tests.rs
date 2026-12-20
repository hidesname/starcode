use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use star_protocol::{
    ApprovalRequest, ChatMessage, MessageRole, ModelDescriptor, PermissionMode, ProviderCapabilities,
    ProviderConfig, ProviderKind, ToolStepStatus,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};

use super::*;
use crate::cli::{ClaudeParser, CodexParser, LineParser, OpencodeParser};

// ====================================================================== helpers

fn provider(kind: ProviderKind, base_url: Option<&str>, key: Option<&str>) -> ProviderConfig {
    ProviderConfig {
        id: "p".into(),
        name: "Test Provider".into(),
        kind,
        enabled: true,
        base_url: base_url.map(str::to_string),
        api_key: key.map(str::to_string),
        command: None,
        args: vec![],
        headers: BTreeMap::new(),
        models: vec![],
        capabilities: ProviderCapabilities::default(),
    }
}

fn chat(role: MessageRole, text: &str) -> ChatMessage {
    ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        thread_id: "t".into(),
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
        turn_mode: star_protocol::TurnMode::Normal,
        is_compaction: false,
        created_at: String::new(),
    }
}

fn request(p: ProviderConfig, cwd: &std::path::Path, mode: PermissionMode, prompt: &str) -> RunRequest {
    RunRequest {
        thread_id: "thread-1".into(),
        run_id: "run-1".into(),
        cwd: Some(cwd.to_string_lossy().to_string()),
        provider: p,
        model_id: "test-model".into(),
        effort: None,
        permission_mode: mode,
        history: vec![],
        user_prompt: prompt.into(),
        ssh_hosts: vec![],
        ssh_mcp: None,
        subagent_depth: 0,
        read_only_tools: false,
        system_override: None,
        custom_instructions: None,
        attachments: vec![],
        turn_mode: star_protocol::TurnMode::Normal,
        workspace_instructions: None,
        mcp_pool: None,
        data_dir: None,
        skills: vec![],
        pure_chat: false,
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("star-providers-{tag}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[derive(Default)]
struct RecordingGate {
    seen: Mutex<Vec<ApprovalRequest>>,
    answer: bool,
}

#[async_trait::async_trait]
impl ApprovalGate for RecordingGate {
    async fn request_approval(&self, req: ApprovalRequest) -> bool {
        self.seen.lock().unwrap().push(req);
        self.answer
    }
}

fn texts(events: &[AgentEvent]) -> String {
    events.iter().filter_map(|e| if let AgentEvent::TextDelta(t) = e { Some(t.as_str()) } else { None }).collect()
}

fn reasoning(events: &[AgentEvent]) -> String {
    events.iter().filter_map(|e| if let AgentEvent::ReasoningDelta(t) = e { Some(t.as_str()) } else { None }).collect()
}

fn steps(events: &[AgentEvent]) -> Vec<star_protocol::ToolStep> {
    events.iter().filter_map(|e| if let AgentEvent::ToolStep(s) = e { Some(s.clone()) } else { None }).collect()
}

fn drain(rx: &mut mpsc::UnboundedReceiver<AgentEvent>) -> Vec<AgentEvent> {
    let mut v = Vec::new();
    while let Ok(e) = rx.try_recv() {
        v.push(e);
    }
    v
}

fn ctx_for(req: RunRequest) -> (TurnCtx, mpsc::UnboundedReceiver<AgentEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let (_ctx_cancel_tx, cancel) = watch::channel(false);
    (TurnCtx::new(req, tx, Arc::new(AutoApprove), cancel, http_client(), vec![]), rx)
}

/// Minimal HTTP server answering each sequential request with the next canned body.
async fn mock_server(responses: Vec<(&'static str, String)>) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        for (ctype, body) in responses {
            let Ok((mut sock, _)) = listener.accept().await else { return };
            let (line, req_body) = read_request(&mut sock).await;
            seen2.lock().unwrap().push((line, serde_json::from_slice(&req_body).unwrap_or(Value::Null)));
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = sock.write_all(head.as_bytes()).await;
            let _ = sock.write_all(body.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });
    (format!("http://{addr}"), seen)
}

async fn read_request(sock: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let header_end = loop {
        let n = sock.read(&mut tmp).await.unwrap();
        if n == 0 {
            break buf.len();
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let len = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < len {
        let n = sock.read(&mut tmp).await.unwrap();
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    (head.lines().next().unwrap_or("").to_string(), body)
}

fn sse(events: &[Value]) -> String {
    let mut s = String::new();
    for e in events {
        s.push_str(&format!("data: {e}\n\n"));
    }
    s
}

// ====================================================================== misc

#[test]
fn effort_parsing() {
    assert_eq!(Effort::parse(Some("High")), Some(Effort::High));
    assert_eq!(Effort::parse(Some(" max ")), Some(Effort::Max));
    assert_eq!(Effort::parse(Some("minimal")), Some(Effort::Low));
    assert_eq!(Effort::parse(Some("whatever")), None);
    assert_eq!(Effort::parse(None), None);
    assert_eq!(Effort::Max.openai_level(), "high");
}

#[test]
fn conversation_dedupes_current_prompt() {
    let hist = vec![chat(MessageRole::User, "first"), chat(MessageRole::Assistant, "answer"), chat(MessageRole::User, "second")];
    let c = conversation(&hist, "second");
    assert_eq!(c.len(), 3);
    assert_eq!(c[2], (MessageRole::User, "second".to_string()));
    let c = conversation(&hist, "third");
    assert_eq!(c.len(), 4);
    let c = conversation(&[chat(MessageRole::Assistant, "  ")], "x");
    assert_eq!(c, vec![(MessageRole::User, "x".to_string())]);
}

#[test]
fn cli_prompt_includes_history() {
    let dir = temp_dir("prompt");
    let mut req = request(provider(ProviderKind::ClaudeCli, None, None), &dir, PermissionMode::Supervised, "now this");
    let (ctx, _rx) = ctx_for(req.clone());
    assert_eq!(cli::cli_prompt(&ctx, 10_000), "now this");
    req.history = vec![chat(MessageRole::User, "earlier q"), chat(MessageRole::Assistant, "earlier a"), chat(MessageRole::User, "now this")];
    let (ctx, _rx) = ctx_for(req);
    let p = cli::cli_prompt(&ctx, 10_000);
    assert!(p.contains("User: earlier q"));
    assert!(p.contains("Assistant: earlier a"));
    assert!(p.ends_with("now this"));
    assert_eq!(p.matches("now this").count(), 1);
}

#[test]
fn truncate_and_api_error_message() {
    assert_eq!(truncate("hello", 10), "hello");
    let t = truncate("héllo wörld", 2);
    assert!(t.starts_with('h') && t.contains("truncated"));
    assert_eq!(api_error_message(r#"{"error":{"message":"bad key"}}"#), "bad key");
    assert_eq!(api_error_message(r#"[{"error":{"message":"quota"}}]"#), "quota");
    assert_eq!(api_error_message(r#"{"error":"nope"}"#), "nope");
    assert_eq!(api_error_message("plain"), "plain");
}

#[test]
fn approval_policy_matrix() {
    use tools::{
        LIST_DIR, READ_FILE, RUN_COMMAND, SSH_EXEC, SSH_INSTALL, SSH_LIST_HOSTS, SSH_READ_FILE,
        SSH_WRITE_FILE, WEB_SEARCH, WRITE_FILE, needs_approval,
    };
    let s = PermissionMode::Supervised;
    let a = PermissionMode::AutoAcceptEdits;
    let f = PermissionMode::FullAccess;
    assert!(needs_approval(&s, WRITE_FILE) && needs_approval(&s, RUN_COMMAND));
    assert!(needs_approval(&s, SSH_EXEC) && needs_approval(&s, SSH_INSTALL) && needs_approval(&s, SSH_WRITE_FILE));
    assert!(!needs_approval(&s, READ_FILE) && !needs_approval(&s, LIST_DIR) && !needs_approval(&s, WEB_SEARCH));
    assert!(!needs_approval(&s, SSH_LIST_HOSTS) && !needs_approval(&s, SSH_READ_FILE));
    assert!(!needs_approval(&a, WRITE_FILE) && !needs_approval(&a, SSH_WRITE_FILE));
    assert!(needs_approval(&a, RUN_COMMAND) && needs_approval(&a, SSH_EXEC) && needs_approval(&a, SSH_INSTALL));
    assert!(!needs_approval(&f, WRITE_FILE) && !needs_approval(&f, RUN_COMMAND) && !needs_approval(&f, SSH_EXEC));
    assert!(needs_approval(&s, tools::EDIT_FILE) && needs_approval(&s, tools::APPLY_PATCH) && needs_approval(&s, tools::SSH_EDIT_FILE));
    assert!(!needs_approval(&a, tools::EDIT_FILE) && !needs_approval(&a, tools::APPLY_PATCH));
    assert!(!needs_approval(&s, tools::GREP_SEARCH) && !needs_approval(&s, tools::GLOB));
    assert!(!needs_approval(&s, tools::ASK_QUESTION));
    assert_eq!(tools::tool_specs().len(), 19);
}

// ====================================================================== discovery / views

#[test]
fn local_url_detection() {
    assert!(is_local_url("http://127.0.0.1:11434/v1"));
    assert!(is_local_url("http://localhost:1234/v1"));
    assert!(is_local_url("http://[::1]:8080"));
    assert!(is_local_url("http://192.168.1.20:8000/v1"));
    assert!(is_local_url("http://172.20.0.1/v1"));
    assert!(!is_local_url("http://172.40.0.1/v1"));
    assert!(!is_local_url("https://api.openai.com/v1"));
    assert!(!is_local_url("https://openrouter.ai/api/v1"));
}

#[test]
fn views_never_leak_api_keys() {
    let secret = "sk-super-secret-123";
    let mut remote = provider(ProviderKind::OpenaiCompatible, Some("https://api.openai.com/v1"), Some(secret));
    remote.headers.insert("Authorization".into(), format!("Bearer {secret}"));
    let no_key = provider(ProviderKind::OpenaiCompatible, Some("https://openrouter.ai/api/v1"), None);
    let local = provider(ProviderKind::OpenaiCompatible, Some("http://127.0.0.1:11434/v1"), None);
    let mut disabled = provider(ProviderKind::Anthropic, Some("https://api.anthropic.com"), Some(secret));
    disabled.enabled = false;
    let gem_empty_key = provider(ProviderKind::Gemini, None, Some("   "));
    let mut cli_missing = provider(ProviderKind::ClaudeCli, None, None);
    cli_missing.command = Some("definitely-not-a-real-binary-xyz".into());

    let views = ProviderRunner::build_provider_views(&[remote, no_key, local, disabled, gem_empty_key, cli_missing]);
    let json = serde_json::to_string(&views).unwrap();
    assert!(!json.contains(secret), "api key leaked: {json}");
    assert!(!json.contains("apiKey"));

    assert!(views[0].available && views[0].has_api_key);
    assert!(!views[1].available && !views[1].has_api_key);
    assert_eq!(views[1].status_detail.as_deref(), Some("API key required"));
    assert!(views[2].available, "local endpoints need no key");
    assert!(!views[3].available && views[3].has_api_key);
    assert!(views[3].status_detail.as_deref().unwrap().starts_with("Disabled"));
    assert!(!views[4].available && !views[4].has_api_key);
    assert!(!views[5].available);
    assert!(views[5].status_detail.as_deref().unwrap().contains("not found"));
}

#[test]
fn shim_target_parsing() {
    let npm = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n";
    assert_eq!(discovery::shim_target(npm).as_deref(), Some("node_modules\\@anthropic-ai\\claude-code\\cli.js"));
    let old = "@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\node_modules\\opencode-ai\\bin\\opencode\" %*\r\n) ELSE (\r\n  node  \"%~dp0\\node_modules\\opencode-ai\\bin\\opencode\" %*\r\n)";
    assert_eq!(discovery::shim_target(old).as_deref(), Some("node_modules\\opencode-ai\\bin\\opencode"));
    assert_eq!(discovery::shim_target("@echo off\r\nfoo.exe %*"), None);
}

#[test]
fn find_and_unwrap_shims() {
    let dir = temp_dir("bin");
    #[cfg(windows)]
    {
        let pkg = dir.join("node_modules").join("fake-cli");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("cli.js"), "console.log('hi')").unwrap();
        std::fs::write(dir.join("node.exe"), "").unwrap();
        std::fs::write(dir.join("fakecli.cmd"), "@\"%~dp0\\node.exe\" \"%~dp0\\node_modules\\fake-cli\\cli.js\" %*\r\n").unwrap();
        let found = discovery::find_executable_in("fakecli", std::slice::from_ref(&dir)).unwrap();
        assert!(found.to_string_lossy().to_lowercase().ends_with("fakecli.cmd"));
        let r = discovery::resolve_found(found);
        assert!(r.program.ends_with("node.exe"));
        assert!(r.prefix_args[0].ends_with("cli.js"));

        std::fs::write(dir.join("other.ps1"), "Write-Output hi").unwrap();
        let ps = discovery::resolve_found(discovery::find_executable_in("other", std::slice::from_ref(&dir)).unwrap());
        assert!(ps.prefix_args.contains(&"-File".to_string()));
        assert!(ps.prefix_args.last().unwrap().ends_with("other.ps1"));

        std::fs::write(dir.join("native.exe"), "").unwrap();
        let n = discovery::find_executable_in("native", std::slice::from_ref(&dir)).unwrap();
        assert_eq!(discovery::resolve_found(n.clone()), ResolvedCommand::direct(n));

        // `@openai/codex/bin/codex.js` resolves directly to its native `codex.exe` binary
        // so Windows never flashes an empty CMD window via Node's child_process.spawn.
        let codex_bin = dir.join("node_modules").join("@openai").join("codex").join("bin");
        let codex_native_dir = dir
            .join("node_modules")
            .join("@openai")
            .join("codex")
            .join("node_modules")
            .join("@openai")
            .join("codex-win32-x64")
            .join("vendor")
            .join("x86_64-pc-windows-msvc")
            .join("bin");
        std::fs::create_dir_all(&codex_bin).unwrap();
        std::fs::create_dir_all(&codex_native_dir).unwrap();
        std::fs::write(codex_bin.join("codex.js"), "// launcher").unwrap();
        std::fs::write(codex_native_dir.join("codex.exe"), "").unwrap();
        std::fs::write(
            dir.join("codex.cmd"),
            "@\"%~dp0\\node.exe\" \"%~dp0\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n",
        )
        .unwrap();
        let codex_found = discovery::find_executable_in("codex", std::slice::from_ref(&dir)).unwrap();
        let codex_resolved = discovery::resolve_found(codex_found);
        assert!(codex_resolved.program.ends_with("codex.exe"));
        assert!(codex_resolved.prefix_args.is_empty());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("fakecli");
        std::fs::write(&p, "#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(discovery::find_executable_in("fakecli", std::slice::from_ref(&dir)), Some(p));
    }
    assert_eq!(discovery::find_executable_in("missing-tool", std::slice::from_ref(&dir)), None);
    let _ = std::fs::remove_dir_all(dir);
}

// ====================================================================== OpenAI-compatible parsing

#[test]
fn openai_chunk_accumulation() {
    let mut acc = openai::StepAcc::default();
    let d = acc.apply_data(r#"{"choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"thinking"}}]}"#).unwrap();
    assert_eq!(d, vec![openai::Delta::Reasoning("thinking".into())]);
    let d = acc.apply_data(r#"{"choices":[{"index":0,"delta":{"reasoning":"more"}}]}"#).unwrap();
    assert_eq!(d, vec![openai::Delta::Reasoning("more".into())]);
    let d = acc.apply_data(r#"{"choices":[{"index":0,"delta":{"content":"Hel"}}]}"#).unwrap();
    assert_eq!(d, vec![openai::Delta::Text("Hel".into())]);
    acc.apply_data(r#"{"choices":[{"index":0,"delta":{"content":"lo"}}]}"#).unwrap();
    acc.apply_data(r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"read_file","arguments":""}}]}}]}"#).unwrap();
    acc.apply_data(r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":"}}]}}]}"#).unwrap();
    acc.apply_data(r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"a.txt\"}"}}]}}]}"#).unwrap();
    acc.apply_data(r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"call_2","function":{"name":"list_dir","arguments":"{}"}}]}}]}"#).unwrap();
    acc.apply_data(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#).unwrap();
    acc.apply_data(r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":34,"cost":0.001}}"#).unwrap();
    acc.apply_data("[DONE]").unwrap();
    assert!(acc.done);
    assert_eq!(acc.text, "Hello");
    assert_eq!(acc.finish_reason.as_deref(), Some("tool_calls"));
    assert_eq!((acc.input_tokens, acc.output_tokens, acc.cost_usd), (Some(12), Some(34), Some(0.001)));
    let calls = acc.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].id, "call_1");
    assert_eq!(calls[0].name, "read_file");
    assert_eq!(calls[0].arguments, r#"{"path":"a.txt"}"#);
    assert_eq!(calls[1].name, "list_dir");

    let mut acc = openai::StepAcc::default();
    let err = acc.apply_data(r#"{"error":{"message":"rate limited"}}"#).unwrap_err();
    assert!(err.to_string().contains("rate limited"));
    // Missing ids get generated.
    let mut acc = openai::StepAcc::default();
    acc.apply_data(r#"{"choices":[{"delta":{"tool_calls":[{"function":{"name":"list_dir","arguments":{"path":"."}}}]}}]}"#).unwrap();
    let calls = acc.calls();
    assert!(calls[0].id.starts_with("call_0_"));
    assert_eq!(calls[0].arguments, r#"{"path":"."}"#);
}

#[tokio::test]
async fn openai_agent_loop_with_tools_and_approval() {
    let dir = temp_dir("oa");
    let step1 = sse(&[
        json!({"choices":[{"index":0,"delta":{"reasoning_content":"plan it"}}]}),
        json!({"choices":[{"index":0,"delta":{"content":"Writing the file."}}]}),
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_w","type":"function","function":{"name":"write_file","arguments":"{\"path\":\"out/hello.txt\","}}]}}]}),
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"content\":\"hi there\"}"}}]}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":5}}),
    ]) + "data: [DONE]\n\n";
    let step2 = sse(&[
        json!({"choices":[{"index":0,"delta":{"content":"Done!"}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":3}}),
    ]) + "data: [DONE]\n\n";
    let (base, seen) = mock_server(vec![("text/event-stream", step1), ("text/event-stream", step2)]).await;

    let p = provider(ProviderKind::OpenaiCompatible, Some(&format!("{base}/v1/")), Some("sk-test"));
    let req = request(p, &dir, PermissionMode::Supervised, "write hello");
    let gate = Arc::new(RecordingGate { answer: true, ..Default::default() });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    ProviderRunner::new().run_turn(req, tx, gate.clone(), cancel_rx).await.unwrap();
    let events = drain(&mut rx);

    assert_eq!(std::fs::read_to_string(dir.join("out").join("hello.txt")).unwrap(), "hi there");
    assert!(texts(&events).starts_with("Writing the file."));
    assert!(texts(&events).ends_with("Done!"));
    assert_eq!(reasoning(&events), "plan it");
    let st = steps(&events);
    assert_eq!(st.len(), 2);
    assert_eq!(st[0].status, ToolStepStatus::Running);
    assert_eq!(st[1].status, ToolStepStatus::Completed);
    assert_eq!(st[1].id, "call_w");
    assert_eq!(st[1].summary, "Write out/hello.txt");
    let approvals = gate.seen.lock().unwrap();
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0].title, "Write file");
    assert_eq!(approvals[0].command, "out/hello.txt");
    assert_eq!(approvals[0].thread_id, "thread-1");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::ApprovalNeeded(a) if a.id == approvals[0].id)));
    let last_usage = events.iter().rev().find_map(|e| match e {
        AgentEvent::Usage { input_tokens, output_tokens, .. } => Some((*input_tokens, *output_tokens)),
        _ => None,
    });
    assert_eq!(last_usage, Some((Some(30), Some(8))));
    assert!(matches!(events.last(), Some(AgentEvent::Done)));

    let reqs = seen.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[0].0.starts_with("POST /v1/chat/completions"));
    assert_eq!(reqs[0].1["stream"], json!(true));
    assert_eq!(reqs[0].1["tools"].as_array().unwrap().len(), 19);
    let msgs = reqs[1].1["messages"].as_array().unwrap();
    assert_eq!(msgs[0]["role"], "system");
    assert_eq!(msgs[1]["content"], "write hello");
    assert_eq!(msgs[2]["tool_calls"][0]["function"]["name"], "write_file");
    assert_eq!(msgs[3]["role"], "tool");
    assert_eq!(msgs[3]["tool_call_id"], "call_w");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn openai_declined_write_is_not_performed() {
    let dir = temp_dir("oa-decline");
    let step1 = sse(&[json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"write_file","arguments":"{\"path\":\"x.txt\",\"content\":\"no\"}"}}]},"finish_reason":"tool_calls"}]})]);
    let step2 = sse(&[json!({"choices":[{"index":0,"delta":{"content":"ok, skipped"},"finish_reason":"stop"}]})]);
    let (base, seen) = mock_server(vec![("text/event-stream", step1), ("text/event-stream", step2)]).await;
    let p = provider(ProviderKind::OpenaiCompatible, Some(&base), None); // local: no key needed
    let req = request(p, &dir, PermissionMode::Supervised, "try");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_c, cancel) = watch::channel(false);
    ProviderRunner::new().run_turn(req, tx, Arc::new(AutoDecline), cancel).await.unwrap();
    let events = drain(&mut rx);
    assert!(!dir.join("x.txt").exists());
    let st = steps(&events);
    assert_eq!(st.last().unwrap().status, ToolStepStatus::Failed);
    let reqs = seen.lock().unwrap();
    let tool_msg = &reqs[1].1["messages"].as_array().unwrap()[3];
    assert!(tool_msg["content"].as_str().unwrap().contains("declined"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn openai_auto_accept_edits_skips_write_approval_and_runs_list_dir() {
    let dir = temp_dir("oa-auto");
    std::fs::write(dir.join("seen.txt"), "x").unwrap();
    let step1 = sse(&[json!({"choices":[{"index":0,"delta":{"tool_calls":[
        {"index":0,"id":"a","function":{"name":"write_file","arguments":"{\"path\":\"y.txt\",\"content\":\"yes\"}"}},
        {"index":1,"id":"b","function":{"name":"list_dir","arguments":"{}"}}
    ]},"finish_reason":"tool_calls"}]})]);
    let step2 = sse(&[json!({"choices":[{"index":0,"delta":{"content":"fin"},"finish_reason":"stop"}]})]);
    let (base, seen) = mock_server(vec![("text/event-stream", step1), ("text/event-stream", step2)]).await;
    let p = provider(ProviderKind::OpenaiCompatible, Some(&base), None);
    let req = request(p, &dir, PermissionMode::AutoAcceptEdits, "go");
    let gate = Arc::new(RecordingGate { answer: false, ..Default::default() });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_c, cancel) = watch::channel(false);
    ProviderRunner::new().run_turn(req, tx, gate.clone(), cancel).await.unwrap();
    drain(&mut rx);
    assert!(gate.seen.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("y.txt")).unwrap(), "yes");
    let reqs = seen.lock().unwrap();
    let msgs = reqs[1].1["messages"].as_array().unwrap();
    assert!(msgs[4]["content"].as_str().unwrap().contains("seen.txt"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn openai_http_error_is_reported() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        read_request(&mut sock).await;
        let body = r#"{"error":{"message":"Incorrect API key"}}"#;
        let resp = format!("HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        sock.write_all(resp.as_bytes()).await.unwrap();
    });
    let dir = temp_dir("oa-err");
    let p = provider(ProviderKind::OpenaiCompatible, Some(&format!("http://{addr}")), Some("bad"));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_c, cancel) = watch::channel(false);
    let err = ProviderRunner::new()
        .run_turn(request(p, &dir, PermissionMode::FullAccess, "hi"), tx, Arc::new(AutoApprove), cancel)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("401"));
    let events = drain(&mut rx);
    assert!(matches!(events.last(), Some(AgentEvent::Error(m)) if m.contains("Incorrect API key")));
}

#[tokio::test]
async fn openai_cancel_mid_stream_ends_with_done() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        read_request(&mut sock).await;
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        sock.write_all(head.as_bytes()).await.unwrap();
        sock.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    });
    let dir = temp_dir("oa-cancel");
    let p = provider(ProviderKind::OpenaiCompatible, Some(&format!("http://{addr}")), None);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel) = watch::channel(false);
    let runner = ProviderRunner::new();
    let handle = tokio::spawn(async move {
        runner.run_turn(request(p, &dir, PermissionMode::FullAccess, "hi"), tx, Arc::new(AutoApprove), cancel).await
    });
    // Wait for the first delta, then cancel.
    let first = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
    assert!(matches!(first, AgentEvent::TextDelta(ref t) if t == "partial"));
    cancel_tx.send(true).unwrap();
    let res = tokio::time::timeout(std::time::Duration::from_secs(10), handle).await.expect("cancel took too long").unwrap();
    assert!(res.is_ok());
    let rest = drain(&mut rx);
    assert!(matches!(rest.last(), Some(AgentEvent::Done)));
}

// ====================================================================== Anthropic

#[test]
fn anthropic_event_accumulation() {
    let mut acc = anthropic::MessageAcc::default();
    let evs = [
        json!({"type":"message_start","message":{"id":"m","usage":{"input_tokens":100,"cache_read_input_tokens":20,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"Let me "}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"think."}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig123"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Reading."}}),
        json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"read_file","input":{}}}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"\"src/main.rs\"}"}}),
        json!({"type":"ping"}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":42}}),
        json!({"type":"message_stop"}),
    ];
    let mut deltas = Vec::new();
    for e in &evs {
        deltas.extend(acc.apply(&e.to_string()).unwrap());
    }
    assert_eq!(
        deltas,
        vec![
            anthropic::Delta::Thinking("Let me ".into()),
            anthropic::Delta::Thinking("think.".into()),
            anthropic::Delta::Text("Reading.".into()),
        ]
    );
    assert!(acc.stopped);
    assert_eq!(acc.stop_reason.as_deref(), Some("tool_use"));
    assert_eq!((acc.input_tokens, acc.output_tokens), (Some(120), Some(42)));
    assert_eq!(acc.tool_uses(), vec![("toolu_1".to_string(), "read_file".to_string(), r#"{"path":"src/main.rs"}"#.to_string())]);
    let content = acc.assistant_content();
    assert_eq!(content[0], json!({"type":"thinking","thinking":"Let me think.","signature":"sig123"}));
    assert_eq!(content[1], json!({"type":"text","text":"Reading."}));
    assert_eq!(content[2], json!({"type":"tool_use","id":"toolu_1","name":"read_file","input":{"path":"src/main.rs"}}));

    let mut acc = anthropic::MessageAcc::default();
    let err = acc.apply(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#).unwrap_err();
    assert!(err.to_string().contains("Overloaded"));
}

#[test]
fn anthropic_history_alternates() {
    let conv = vec![
        (MessageRole::Assistant, "orphan".to_string()),
        (MessageRole::User, "a".to_string()),
        (MessageRole::User, "b".to_string()),
        (MessageRole::System, "sys".to_string()),
        (MessageRole::Assistant, "c".to_string()),
        (MessageRole::User, "d".to_string()),
    ];
    let msgs = anthropic::initial_messages(conv);
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0], json!({"role":"user","content":"a\n\nb"}));
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(anthropic::messages_url("https://api.anthropic.com/"), "https://api.anthropic.com/v1/messages");
    assert_eq!(anthropic::messages_url("https://proxy/v1"), "https://proxy/v1/messages");
}

#[tokio::test]
async fn anthropic_agent_loop_end_to_end() {
    let dir = temp_dir("anth");
    std::fs::write(dir.join("a.txt"), "file body").unwrap();
    let ev = |v: Value| format!("event: {}\ndata: {}\n\n", v["type"].as_str().unwrap(), v);
    let step1 = [
        json!({"type":"message_start","message":{"usage":{"input_tokens":50,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"tu1","name":"read_file","input":{}}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a.txt\"}"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":10}}),
        json!({"type":"message_stop"}),
    ]
    .into_iter()
    .map(ev)
    .collect::<String>();
    let step2 = [
        json!({"type":"message_start","message":{"usage":{"input_tokens":70,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"It says: file body"}}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}),
        json!({"type":"message_stop"}),
    ]
    .into_iter()
    .map(ev)
    .collect::<String>();
    let (base, seen) = mock_server(vec![("text/event-stream", step1), ("text/event-stream", step2)]).await;
    let p = provider(ProviderKind::Anthropic, Some(&base), Some("ak"));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_c, cancel) = watch::channel(false);
    ProviderRunner::new()
        .run_turn(request(p, &dir, PermissionMode::Supervised, "read a.txt"), tx, Arc::new(AutoDecline), cancel)
        .await
        .unwrap();
    let events = drain(&mut rx);
    assert_eq!(texts(&events), "It says: file body");
    let st = steps(&events);
    assert_eq!(st.last().unwrap().status, ToolStepStatus::Completed);
    assert_eq!(st.last().unwrap().output.as_deref(), Some("file body"));
    let reqs = seen.lock().unwrap();
    assert!(reqs[0].0.starts_with("POST /v1/messages"));
    let msgs = reqs[1].1["messages"].as_array().unwrap();
    assert_eq!(msgs[1]["content"][0]["type"], "tool_use");
    assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
    assert_eq!(msgs[2]["content"][0]["content"], "file body");
    let usage = events.iter().rev().find_map(|e| match e {
        AgentEvent::Usage { input_tokens, output_tokens, .. } => Some((*input_tokens, *output_tokens)),
        _ => None,
    });
    assert_eq!(usage, Some((Some(120), Some(15))));
    let _ = std::fs::remove_dir_all(dir);
}

// ====================================================================== Gemini

#[test]
fn gemini_stream_accumulation() {
    let mut acc = gemini::StreamAcc::default();
    let d = acc.apply(r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"pondering","thought":true}]}}]}"#).unwrap();
    assert_eq!(d, vec![gemini::Delta::Thought("pondering".into())]);
    acc.apply(r#"{"candidates":[{"content":{"parts":[{"text":"Hel"}]}}]}"#).unwrap();
    let d = acc.apply(r#"{"candidates":[{"content":{"parts":[{"text":"lo"}]}}],"usageMetadata":{"promptTokenCount":9,"candidatesTokenCount":4,"thoughtsTokenCount":6}}"#).unwrap();
    assert_eq!(d, vec![gemini::Delta::Text("lo".into())]);
    acc.apply(r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"list_dir","args":{"path":"src"}},"thoughtSignature":"abc"}]},"finishReason":"STOP"}]}"#).unwrap();
    assert_eq!(acc.parts.len(), 3, "thought, merged text, function call: {:?}", acc.parts);
    assert_eq!(acc.parts[1], json!({"text":"Hello"}));
    assert_eq!(acc.parts[2]["thoughtSignature"], "abc");
    assert_eq!(acc.calls, vec![(None, "list_dir".to_string(), json!({"path":"src"}))]);
    assert_eq!((acc.prompt_tokens, acc.output_tokens), (Some(9), Some(10)));
    assert_eq!(acc.finish_reason.as_deref(), Some("STOP"));

    let mut acc = gemini::StreamAcc::default();
    assert!(acc.apply(r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#).is_err());
    assert_eq!(
        gemini::stream_url("https://generativelanguage.googleapis.com/v1beta/", "models/gemini-2.5-pro"),
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent"
    );
    let contents = gemini::initial_contents(vec![(MessageRole::User, "a".into()), (MessageRole::Assistant, "b".into())]);
    assert_eq!(contents[1]["role"], "model");
}

#[tokio::test]
async fn gemini_end_to_end_uses_key_query() {
    let dir = temp_dir("gem");
    let body = sse(&[
        json!({"candidates":[{"content":{"parts":[{"text":"hmm","thought":true}]}}]}),
        json!({"candidates":[{"content":{"parts":[{"text":"Answer"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2}}),
    ]);
    let (base, seen) = mock_server(vec![("text/event-stream", body)]).await;
    let mut p = provider(ProviderKind::Gemini, Some(&base), Some("gkey"));
    p.models = vec![ModelDescriptor {
        id: "test-model".into(),
        label: "T".into(),
        context_window: None,
        input_cost_per_m: None,
        output_cost_per_m: None,
        effort_levels: vec!["Low".into()],
        default_effort: None,
    }];
    let mut req = request(p, &dir, PermissionMode::Supervised, "q");
    req.effort = Some("Low".into());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_c, cancel) = watch::channel(false);
    ProviderRunner::new().run_turn(req, tx, Arc::new(AutoApprove), cancel).await.unwrap();
    let events = drain(&mut rx);
    assert_eq!(texts(&events), "Answer");
    assert_eq!(reasoning(&events), "hmm");
    let reqs = seen.lock().unwrap();
    assert!(reqs[0].0.contains("/v1beta/models/test-model:streamGenerateContent?alt=sse&key=gkey"));
    assert_eq!(reqs[0].1["generationConfig"]["thinkingConfig"]["thinkingBudget"], 1024);
    assert!(reqs[0].1["tools"][0]["functionDeclarations"].as_array().unwrap().len() == 19);
}

// ====================================================================== CLI parsers

#[test]
fn claude_parser_stream_json() {
    let mut p = ClaudeParser::new();
    let lines = [
        r#"{"type":"system","subtype":"init","session_id":"s"}"#,
        r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"Hi "}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"there"}}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"Hi there"}]}}"#,
        r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"ls -la","description":"list"}}]}}"#,
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu_1","content":[{"type":"text","text":"file.txt"}],"is_error":false}]}}"#,
        r#"{"type":"assistant","message":{"id":"msg_2","content":[{"type":"text","text":"All done."}]}}"#,
        r#"{"type":"result","subtype":"success","is_error":false,"result":"All done.","total_cost_usd":0.0123,"usage":{"input_tokens":10,"cache_read_input_tokens":90,"output_tokens":50}}"#,
        "not json at all",
    ];
    let events: Vec<AgentEvent> = lines.iter().flat_map(|l| p.parse_line(l)).collect();
    assert_eq!(texts(&events), "Hi there\n\nAll done.");
    assert_eq!(reasoning(&events), "hmm");
    let st = steps(&events);
    assert_eq!(st.len(), 2);
    assert_eq!(st[0].summary, "ls -la");
    assert_eq!(st[0].status, ToolStepStatus::Running);
    assert_eq!(st[1].id, "tu_1");
    assert_eq!(st[1].name, "Bash");
    assert_eq!(st[1].output.as_deref(), Some("file.txt"));
    assert_eq!(st[1].status, ToolStepStatus::Completed);
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Usage { input_tokens: Some(100), output_tokens: Some(50), cost_usd: Some(c) } if (*c - 0.0123).abs() < 1e-9)));
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error(_))));

    let mut p = ClaudeParser::new();
    let ev = p.parse_line(r#"{"type":"result","subtype":"error_max_turns","is_error":true,"result":""}"#);
    assert!(ev.iter().any(|e| matches!(e, AgentEvent::Error(m) if m.contains("error_max_turns"))));
    // Without partial messages the final result is used as a fallback text.
    let mut p = ClaudeParser::new();
    let ev = p.parse_line(r#"{"type":"result","subtype":"success","result":"Only result"}"#);
    assert_eq!(texts(&ev), "Only result");
}

#[test]
fn codex_parser_item_format() {
    let mut p = CodexParser::new();
    let lines = [
        r#"{"type":"thread.started","thread_id":"t1"}"#,
        r#"{"type":"turn.started"}"#,
        r#"{"type":"item.completed","item":{"id":"item_0","type":"reasoning","text":"**Planning**"}}"#,
        r#"{"type":"item.started","item":{"id":"item_1","type":"command_execution","command":"bash -lc ls","aggregated_output":"","status":"in_progress"}}"#,
        r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"bash -lc ls","aggregated_output":"a.rs\n","exit_code":0,"status":"completed"}}"#,
        r#"{"type":"item.completed","item":{"id":"item_2","type":"file_change","changes":[{"path":"src/a.rs","kind":"update"}],"status":"completed"}}"#,
        r#"{"type":"item.completed","item":{"id":"item_3","type":"agent_message","text":"Finished."}}"#,
        r#"{"type":"error","message":"Reconnecting... 1/5"}"#,
        r#"{"type":"turn.completed","usage":{"input_tokens":1000,"cached_input_tokens":200,"output_tokens":300}}"#,
    ];
    let events: Vec<AgentEvent> = lines.iter().flat_map(|l| p.parse_line(l)).collect();
    assert_eq!(texts(&events), "Finished.");
    assert!(reasoning(&events).contains("Planning"));
    let st = steps(&events);
    assert_eq!(st.len(), 3);
    assert_eq!((st[0].status.clone(), st[1].status.clone()), (ToolStepStatus::Running, ToolStepStatus::Completed));
    assert_eq!(st[1].output.as_deref(), Some("a.rs\n"));
    assert_eq!(st[2].summary, "Edit src/a.rs");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Usage { input_tokens: Some(1000), output_tokens: Some(300), .. })));
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Error(_))));

    let failed = p.parse_line(r#"{"type":"turn.failed","error":{"message":"model not found"}}"#);
    assert!(matches!(&failed[0], AgentEvent::Error(m) if m == "model not found"));
    let failed_cmd = p.parse_line(r#"{"type":"item.completed","item":{"id":"x","type":"command_execution","command":"false","aggregated_output":"","exit_code":1,"status":"failed"}}"#);
    assert_eq!(steps(&failed_cmd)[0].status, ToolStepStatus::Failed);
}

#[test]
fn codex_parser_legacy_format() {
    let mut p = CodexParser::new();
    let lines = [
        r#"{"id":"0","msg":{"type":"agent_reasoning_delta","delta":"think"}}"#,
        r#"{"id":"0","msg":{"type":"agent_reasoning","text":"think"}}"#,
        r#"{"id":"0","msg":{"type":"exec_command_begin","call_id":"c1","command":["bash","-lc","echo hi"]}}"#,
        r#"{"id":"0","msg":{"type":"exec_command_end","call_id":"c1","stdout":"hi\n","stderr":"","exit_code":0}}"#,
        r#"{"id":"0","msg":{"type":"agent_message_delta","delta":"Hel"}}"#,
        r#"{"id":"0","msg":{"type":"agent_message_delta","delta":"lo"}}"#,
        r#"{"id":"0","msg":{"type":"agent_message","message":"Hello"}}"#,
        r#"{"id":"0","msg":{"type":"token_count","info":{"total_token_usage":{"input_tokens":5,"output_tokens":7}}}}"#,
    ];
    let events: Vec<AgentEvent> = lines.iter().flat_map(|l| p.parse_line(l)).collect();
    assert_eq!(texts(&events), "Hello");
    assert_eq!(reasoning(&events), "think");
    let st = steps(&events);
    assert_eq!(st[0].summary, "bash -lc echo hi");
    assert_eq!(st[1].output.as_deref(), Some("hi\n"));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Usage { input_tokens: Some(5), output_tokens: Some(7), .. })));
    let err = p.parse_line(r#"{"id":"0","msg":{"type":"error","message":"boom"}}"#);
    assert!(matches!(&err[0], AgentEvent::Error(m) if m == "boom"));
}

#[test]
fn opencode_parser_json_events() {
    let mut p = OpencodeParser::new();
    let lines = [
        r#"{"type":"step_start","timestamp":1,"sessionID":"s","part":{"type":"step-start"}}"#,
        r#"{"type":"reasoning","part":{"type":"reasoning","text":"consider"}}"#,
        r#"{"type":"tool_use","part":{"type":"tool","callID":"call_1","tool":"bash","state":{"status":"running","input":{"command":"ls"}}}}"#,
        r#"{"type":"tool_use","part":{"type":"tool","callID":"call_1","tool":"bash","state":{"status":"completed","input":{"command":"ls"},"output":"x.txt","title":"List files"}}}"#,
        r#"{"type":"text","part":{"type":"text","text":"Here you go."}}"#,
        r#"{"type":"step_finish","part":{"type":"step-finish","tokens":{"input":100,"output":20,"reasoning":5,"cache":{"read":50,"write":0}},"cost":0.002}}"#,
        r#"{"type":"text","part":{"type":"text","text":"More."}}"#,
    ];
    let events: Vec<AgentEvent> = lines.iter().flat_map(|l| p.parse_line(l)).collect();
    assert_eq!(texts(&events), "Here you go.\n\nMore.");
    assert!(reasoning(&events).starts_with("consider"));
    let st = steps(&events);
    assert_eq!(st.len(), 2);
    assert_eq!(st[0].summary, "ls");
    assert_eq!(st[1].summary, "List files");
    assert_eq!(st[1].status, ToolStepStatus::Completed);
    assert_eq!(st[1].output.as_deref(), Some("x.txt"));
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Usage { input_tokens: Some(150), output_tokens: Some(25), cost_usd: Some(c) } if (*c - 0.002).abs() < 1e-9)));
    let err = p.parse_line(r#"{"type":"error","error":{"name":"ProviderAuthError","data":{"message":"No API key"}}}"#);
    assert!(matches!(&err[0], AgentEvent::Error(m) if m == "No API key"));
}

#[test]
fn cli_args_follow_permission_modes() {
    let dir = temp_dir("args");
    let mut req = request(provider(ProviderKind::ClaudeCli, None, None), &dir, PermissionMode::AutoAcceptEdits, "p");
    req.model_id = "claude-sonnet-4-6".into();
    req.effort = Some("High".into());
    let (ctx, _rx) = ctx_for(req.clone());
    let a = cli::claude_args(&ctx);
    assert_eq!(&a[..3], ["-p", "--output-format", "stream-json"]);
    assert!(a.windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]));
    assert!(a.windows(2).any(|w| w == ["--model", "claude-sonnet-4-6"]));

    req.permission_mode = PermissionMode::FullAccess;
    let (ctx, _rx) = ctx_for(req.clone());
    let c = cli::codex_args(&ctx);
    assert_eq!(&c[..2], ["exec", "--json"]);
    assert!(c.contains(&"--dangerously-bypass-approvals-and-sandbox".to_string()));
    assert!(c.contains(&"model_reasoning_effort=\"high\"".to_string()));
    assert_eq!(c.last().unwrap(), "-");

    req.permission_mode = PermissionMode::Supervised;
    req.model_id = "opencode/deepseek-v4-pro".into();
    let (ctx, _rx) = ctx_for(req);
    let o = cli::opencode_args(&ctx, "-dash prompt".into());
    assert_eq!(&o[..5], ["run", "--format", "json", "-m", "opencode/deepseek-v4-pro"]);
    assert_eq!(o.last().unwrap(), " -dash prompt");
    let c = cli::codex_args(&ctx);
    assert!(c.windows(2).any(|w| w == ["--sandbox", "read-only"]));
    let mut auto = ctx.req.clone();
    auto.permission_mode = PermissionMode::AutoAcceptEdits;
    let (actx, _arx) = ctx_for(auto);
    assert!(cli::codex_args(&actx).windows(2).any(|w| w == ["--sandbox", "workspace-write"]));
}

#[tokio::test]
async fn missing_cli_binary_reports_error() {
    let dir = temp_dir("nocli");
    let mut p = provider(ProviderKind::CodexCli, None, None);
    p.command = Some("no-such-codex-binary-zzz".into());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_c, cancel) = watch::channel(false);
    let err = ProviderRunner::new()
        .run_turn(request(p, &dir, PermissionMode::Supervised, "x"), tx, Arc::new(AutoApprove), cancel)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not found"));
    assert!(matches!(drain(&mut rx).last(), Some(AgentEvent::Error(_))));
}

/// Runs a real process through the CLI runner (using the shell as a fake harness that prints
/// stream-json lines) to exercise spawning, line streaming and exit handling.
#[tokio::test]
async fn cli_runner_streams_real_process_output() {
    let dir = temp_dir("fakecli");
    let line1 = r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"from process"}]}}"#;
    let line2 = r#"{"type":"result","subtype":"success","result":"from process","usage":{"input_tokens":1,"output_tokens":2}}"#;
    #[cfg(windows)]
    let (program, content) = ("fake.cmd", format!("@echo off\r\necho {line1}\r\necho {line2}\r\n"));
    #[cfg(not(windows))]
    let (program, content) = ("fake.sh", format!("#!/bin/sh\necho '{line1}'\necho '{line2}'\n"));
    let script = dir.join(program);
    std::fs::write(&script, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (ctx, mut rx) = ctx_for(request(provider(ProviderKind::ClaudeCli, None, None), &dir, PermissionMode::Supervised, "x"));
    let spec = cli::CliSpec {
        resolved: ResolvedCommand::direct(script),
        args: vec![],
        stdin: Some("ignored".into()),
        env: vec![],
        env_remove: vec![],
        label: "fake".into(),
    };
    cli::run_cli(&ctx, spec, Box::new(ClaudeParser::new())).await.unwrap();
    let events = drain(&mut rx);
    assert_eq!(texts(&events), "from process");
    assert!(events.iter().any(|e| matches!(e, AgentEvent::Usage { output_tokens: Some(2), .. })));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn cli_runner_kills_process_on_cancel() {
    let dir = temp_dir("cancelcli");
    #[cfg(windows)]
    let (program, content) = ("slow.cmd", "@echo off\r\necho {\"type\":\"result\",\"result\":\"first\"}\r\nping -n 30 127.0.0.1 >nul\r\n".to_string());
    #[cfg(not(windows))]
    let (program, content) = ("slow.sh", "#!/bin/sh\necho '{\"type\":\"result\",\"result\":\"first\"}'\nsleep 30\n".to_string());
    let script = dir.join(program);
    std::fs::write(&script, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cancel_tx, cancel) = watch::channel(false);
    let ctx = TurnCtx::new(
        request(provider(ProviderKind::ClaudeCli, None, None), &dir, PermissionMode::Supervised, "x"),
        tx,
        Arc::new(AutoApprove),
        cancel,
        http_client(),
        vec![],
    );
    let spec = cli::CliSpec { resolved: ResolvedCommand::direct(script), args: vec![], stdin: None, env: vec![], env_remove: vec![], label: "slow".into() };
    let started = std::time::Instant::now();
    let run = tokio::spawn(async move { cli::run_cli(&ctx, spec, Box::new(ClaudeParser::new())).await });
    let first = tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv()).await.unwrap().unwrap();
    assert!(matches!(first, AgentEvent::TextDelta(ref t) if t == "first"));
    cancel_tx.send(true).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), run).await.expect("cancel hung").unwrap().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(25));
    let _ = std::fs::remove_dir_all(dir);
}

// ====================================================================== ACP

#[test]
fn acp_update_mapping() {
    let mut m = acp::AcpUpdateMapper::new();
    let ev = m.map_update(&json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello"}}));
    assert!(matches!(&ev[0], AgentEvent::TextDelta(t) if t == "Hello"));
    let ev = m.map_update(&json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"Hmm"}}));
    assert!(matches!(&ev[0], AgentEvent::ReasoningDelta(t) if t == "Hmm"));
    let ev = m.map_update(&json!({"sessionUpdate":"tool_call","toolCallId":"tc1","title":"Read main.rs","kind":"read","status":"pending","rawInput":{"path":"main.rs"}}));
    let st = steps(&ev);
    assert_eq!((st[0].id.as_str(), st[0].name.as_str(), st[0].summary.as_str()), ("tc1", "read", "Read main.rs"));
    assert_eq!(st[0].status, ToolStepStatus::Running);
    let ev = m.map_update(&json!({"sessionUpdate":"tool_call_update","toolCallId":"tc1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"fn main() {}"}}]}));
    let st = steps(&ev);
    assert_eq!(st[0].status, ToolStepStatus::Completed);
    assert_eq!(st[0].summary, "Read main.rs", "title is kept from the original call");
    assert_eq!(st[0].output.as_deref(), Some("fn main() {}"));
    assert!(m.map_update(&json!({"sessionUpdate":"plan","entries":[]})).is_empty());
}

#[test]
fn acp_permission_choice() {
    let opts = vec![
        json!({"optionId":"allow","name":"Allow","kind":"allow_once"}),
        json!({"optionId":"always","name":"Always","kind":"allow_always"}),
        json!({"optionId":"deny","name":"Reject","kind":"reject_once"}),
    ];
    assert_eq!(acp::permission_response(&opts, true), json!({"outcome":{"outcome":"selected","optionId":"allow"}}));
    assert_eq!(acp::permission_response(&opts, false), json!({"outcome":{"outcome":"selected","optionId":"deny"}}));
    assert_eq!(acp::permission_response(&opts[..2], false), json!({"outcome":{"outcome":"cancelled"}}));
}

// ====================================================================== probe parsing

#[test]
fn probe_model_list_parsing() {
    let oa = probe::parse_openai_models(&json!({"object":"list","data":[{"id":"gpt-4.1"},{"id":"anthropic/claude","name":"Claude","context_length":200000,"pricing":{"prompt":"0.000003","completion":"0.000015"}},{"id":"gpt-4.1"}]}));
    assert_eq!(oa.len(), 2);
    assert_eq!(oa[0].id, "anthropic/claude");
    assert_eq!(oa[0].label, "Claude");
    assert_eq!(oa[0].context_window, Some(200000));
    assert!((oa[0].input_cost_per_m.unwrap() - 3.0).abs() < 1e-9);
    let ollama = probe::parse_openai_models(&json!({"models":[{"name":"llama3.3:latest"}]}));
    assert_eq!(ollama[0].id, "llama3.3:latest");
    let an = probe::parse_anthropic_models(&json!({"data":[{"id":"claude-sonnet-4-5","display_name":"Claude Sonnet 4.5"}]}));
    assert_eq!(an[0].label, "Claude Sonnet 4.5");
    let gm = probe::parse_gemini_models(&json!({"models":[
        {"name":"models/gemini-2.5-pro","displayName":"Gemini 2.5 Pro","inputTokenLimit":1048576,"supportedGenerationMethods":["generateContent"]},
        {"name":"models/embedding-001","supportedGenerationMethods":["embedContent"]}
    ]}));
    assert_eq!(gm.len(), 1);
    assert_eq!(gm[0].id, "gemini-2.5-pro");
}

#[tokio::test]
async fn probe_openai_compatible_lists_models() {
    let (base, seen) = mock_server(vec![("application/json", json!({"data":[{"id":"m1"},{"id":"m2"}]}).to_string())]).await;
    let p = provider(ProviderKind::OpenaiCompatible, Some(&format!("{base}/v1")), Some("k"));
    let r = ProviderRunner::probe_provider(&p).await;
    assert!(r.ok, "{}", r.detail);
    assert_eq!(r.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
    assert!(seen.lock().unwrap()[0].0.starts_with("GET /v1/models"));

    let remote_no_key = provider(ProviderKind::OpenaiCompatible, Some("https://api.openai.com/v1"), None);
    assert!(!ProviderRunner::probe_provider(&remote_no_key).await.ok);
    let mut missing = provider(ProviderKind::OpencodeCli, None, None);
    missing.command = Some("no-such-opencode-zzz".into());
    let r = ProviderRunner::probe_provider(&missing).await;
    assert!(!r.ok && r.detail.contains("not found"));
}

// ====================================================================== tools

#[tokio::test]
async fn run_command_tool_executes_in_cwd() {
    let dir = temp_dir("cmd");
    std::fs::write(dir.join("marker.txt"), "m").unwrap();
    let (ctx, mut rx) = ctx_for(request(provider(ProviderKind::OpenaiCompatible, None, None), &dir, PermissionMode::FullAccess, "x"));
    #[cfg(windows)]
    let cmd = "dir /b && echo \"quoted & ok\"";
    #[cfg(not(windows))]
    let cmd = "ls && echo \"quoted & ok\"";
    let out = tools::execute_tool(&ctx, "c1", tools::RUN_COMMAND, &json!({"command": cmd}).to_string()).await;
    assert!(!out.is_error, "{}", out.output);
    assert!(out.output.contains("marker.txt"));
    assert!(out.output.contains("quoted & ok"));
    assert!(out.output.starts_with("exit code: 0"));
    let failing = tools::execute_tool(&ctx, "c2", tools::RUN_COMMAND, r#"{"command":"exit 3"}"#).await;
    assert!(failing.is_error);
    assert!(failing.output.contains("exit code: 3"));
    let bad = tools::execute_tool(&ctx, "c3", tools::READ_FILE, "{not json").await;
    assert!(bad.is_error);
    let range = tools::execute_tool(&ctx, "c4", tools::READ_FILE, r#"{"path":"marker.txt","start_line":1,"end_line":1}"#).await;
    assert_eq!(range.output, "m");
    let events = drain(&mut rx);
    assert_eq!(steps(&events).len(), 7, "running+final per call, except invalid JSON which only reports final");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn antigravity_parser_and_args() {
    use cli::{AntigravityParser, LineParser, antigravity_args};

    let mut p = AntigravityParser::new();
    assert!(p.parse_line(r#"{"event":"init","conversation_id":"c1","tools":["run_command"]}"#).is_empty());

    let e1 = p.parse_line(
        r#"{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"thinking","thinking_delta":"Checking files..."}}"#,
    );
    assert!(matches!(e1.as_slice(), [AgentEvent::ReasoningDelta(t)] if t == "Checking files..."));

    let e2 = p.parse_line(
        r#"{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","parameters":{"CommandLine":"cargo test"}}}}"#,
    );
    assert!(matches!(e2.as_slice(), [AgentEvent::ToolStep(s)] if s.name == "run_command" && s.summary == "cargo test" && s.status == ToolStepStatus::Running));

    let e3 = p.parse_line(
        r#"{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","output":"ok\n"}}}"#,
    );
    assert!(matches!(e3.as_slice(), [AgentEvent::ToolStep(s)] if s.status == ToolStepStatus::Completed && s.output.as_deref() == Some("ok\n")));

    let e4 = p.parse_line(
        r#"{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"text","text_delta":"All set!"}}"#,
    );
    assert!(matches!(e4.as_slice(), [AgentEvent::TextDelta(t)] if t == "All set!"));

    let e5 = p.parse_line(
        r#"{"event":"result","result":{"status":"SUCCESS","response":"All set!","usage":{"input_tokens":120,"output_tokens":15}}}"#,
    );
    assert!(matches!(
        e5.as_slice(),
        [AgentEvent::Usage { input_tokens: Some(120), output_tokens: Some(15), cost_usd: None }]
    ));

    let dir = std::env::temp_dir();
    let mut primary = provider(ProviderKind::AntigravityCli, None, None);
    primary.id = "antigravity-cli".into();
    let mut req = request(primary, &dir, PermissionMode::AutoAcceptEdits, "hello");
    req.model_id = "gemini-4-neon".into();
    req.effort = Some("Extra".into());
    let (ctx, _rx) = ctx_for(req);
    let args = antigravity_args(&ctx, "hello".into());
    assert_eq!(
        args,
        vec![
            "--output-format",
            "stream-json",
            "--model",
            "gemini-4-neon",
            "--effort",
            "xhigh",
            "--mode",
            "accept-edits",
            "-p",
            "hello"
        ]
    );

    // Secondary Antigravity instances pass `--no-server` to keep accounts isolated.
    let mut secondary = provider(ProviderKind::AntigravityCli, None, None);
    secondary.id = "antigravity-account-2".into();
    let mut req2 = request(secondary, &dir, PermissionMode::Supervised, "hi");
    req2.model_id = "gemini-4-neon".into();
    let (ctx2, _rx2) = ctx_for(req2);
    let args2 = antigravity_args(&ctx2, "hi".into());
    assert!(args2.iter().any(|a| a == "--no-server"));
}

#[test]
fn cli_auth_parsing_and_url_extraction() {
    use crate::auth::{extract_auth_url, parse_auth_status, strip_ansi};
    use star_protocol::ProviderAuthState;

    assert_eq!(strip_ansi("\x1b[32mSigned in\x1b[0m"), "Signed in");
    assert_eq!(
        extract_auth_url(
            "Open this URL in a browser:\n  \x1b[4mhttps://accounts.google.com/o/oauth2/auth?client_id=123&scope=abc\x1b[0m\n"
        )
        .as_deref(),
        Some("https://accounts.google.com/o/oauth2/auth?client_id=123&scope=abc")
    );

    let agy_out = parse_auth_status(
        &ProviderKind::AntigravityCli,
        false,
        "",
        "Error: not signed in; run 'agy.exe login' to sign in",
    );
    assert_eq!(agy_out.state, ProviderAuthState::SignedOut);

    let agy_in = parse_auth_status(
        &ProviderKind::AntigravityCli,
        true,
        "Signed in as rayan@gmail.com\nPlan: Google AI Ultra\n",
        "",
    );
    assert_eq!(agy_in.state, ProviderAuthState::SignedIn);
    assert_eq!(agy_in.account.as_deref(), Some("rayan@gmail.com · Plan: Google AI Ultra"));

    let claude_in = parse_auth_status(
        &ProviderKind::ClaudeCli,
        true,
        r#"{"loggedIn":true,"email":"dev@example.com","subscriptionType":"max"}"#,
        "",
    );
    assert_eq!(claude_in.state, ProviderAuthState::SignedIn);
    assert_eq!(claude_in.account.as_deref(), Some("Claude Max · dev@example.com"));

    let codex_out = parse_auth_status(&ProviderKind::CodexCli, false, "", "Not logged in");
    assert_eq!(codex_out.state, ProviderAuthState::SignedOut);

    let codex_in = parse_auth_status(&ProviderKind::CodexCli, true, "Logged in using ChatGPT\n", "");
    assert_eq!(codex_in.state, ProviderAuthState::SignedIn);
    assert_eq!(codex_in.account.as_deref(), Some("ChatGPT"));

    let agy_models = probe::parse_agy_models(
        "gemini-4-neon-high\tGemini Neon (High)\ngemini-4-neon-xhigh\tGemini Neon (XHigh)\ngemini-4-neon-low\tGemini Neon (Low)\ngemini-pro-orchestrator\tOrchestrator (Carbon)\n",
        &[],
    );
    assert_eq!(agy_models.len(), 2);
    assert_eq!(agy_models[0].id, "gemini-4-neon");
    assert_eq!(agy_models[0].label, "Gemini Neon");
    assert_eq!(agy_models[0].effort_levels, vec!["Low", "High", "Extra"]);
    assert_eq!(agy_models[1].id, "gemini-pro-orchestrator");
    assert_eq!(agy_models[1].label, "Orchestrator (Carbon)");

    let quotas = crate::auth::parse_agy_usage(
        "Gemini Models\tWeekly Limit Remaining\t95%\t2026-12-22T22:37:24Z\nClaude and GPT models\tFive Hour Limit Remaining\t100%\t\n",
    );
    assert_eq!(quotas.len(), 2);
    assert_eq!(quotas[0].group, "Gemini Models");
    assert_eq!(quotas[0].remaining_percent, 95);
    assert_eq!(quotas[0].reset_at.as_deref(), Some("2026-12-22T22:37:24Z"));
    assert_eq!(quotas[1].remaining_percent, 100);
    assert_eq!(quotas[1].reset_at, None);
}

#[tokio::test]
async fn openai_spawn_subagent_runs_isolated_child_and_reports_meta() {
    let dir = temp_dir("subagent");
    std::fs::write(dir.join("notes.txt"), "auth token check ok\n").unwrap();

    // 1) Parent spawns a research subagent
    let parent_step1 = sse(&[
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_sub1","type":"function","function":{"name":"spawn_subagent","arguments":"{\"role\":\"Codebase Auth Auditor\",\"mode\":\"research\",\"prompt\":\"Inspect notes.txt and summarize.\"}"}}]}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":15,"completion_tokens":8}}),
    ]) + "data: [DONE]\n\n";
    // 2) Child subagent calls read_file
    let child_step1 = sse(&[
        json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_r1","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"notes.txt\"}"}}]}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":12,"completion_tokens":5}}),
    ]) + "data: [DONE]\n\n";
    // 3) Child subagent returns its audit report
    let child_step2 = sse(&[
        json!({"choices":[{"index":0,"delta":{"content":"Audit complete: notes.txt says auth token check ok."}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":20,"completion_tokens":10}}),
    ]) + "data: [DONE]\n\n";
    // 4) Parent synthesizes final answer
    let parent_step2 = sse(&[
        json!({"choices":[{"index":0,"delta":{"content":"Parent done."}}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":30,"completion_tokens":4}}),
    ]) + "data: [DONE]\n\n";

    let (base, seen) = mock_server(vec![
        ("text/event-stream", parent_step1),
        ("text/event-stream", child_step1),
        ("text/event-stream", child_step2),
        ("text/event-stream", parent_step2),
    ])
    .await;

    let p = provider(ProviderKind::OpenaiCompatible, Some(&format!("{base}/v1")), Some("sk-test"));
    let req = request(p, &dir, PermissionMode::Supervised, "audit auth via subagent");
    let gate = Arc::new(RecordingGate { answer: true, ..Default::default() });
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    ProviderRunner::new().run_turn(req, tx, gate, cancel_rx).await.unwrap();
    let events = drain(&mut rx);

    assert!(texts(&events).contains("Parent done."));
    let st = steps(&events);
    let final_sub = st
        .iter()
        .rev()
        .find(|s| s.id == "call_sub1" && s.status == ToolStepStatus::Completed)
        .expect("completed spawn_subagent step");
    assert!(final_sub.started_at.is_some());
    assert!(final_sub.duration_ms.is_some());
    let meta = final_sub.subagent.as_ref().expect("subagent metadata");
    assert_eq!(meta.role, "Codebase Auth Auditor");
    assert_eq!(meta.agent_type, "research");
    assert_eq!(meta.tool_count, 1);
    assert_eq!(meta.child_steps, vec!["Read notes.txt".to_string()]);
    assert!(final_sub
        .output
        .as_deref()
        .unwrap_or("")
        .contains("Audit complete: notes.txt says auth token check ok."));

    // Verify child request (index 1) was sandboxed to read-only tools (no write_file / run_command)
    let reqs = seen.lock().unwrap();
    assert_eq!(reqs.len(), 4);
    let child_body = &reqs[1].1;
    let child_tool_names: Vec<String> = child_body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
        .collect();
    assert!(child_tool_names.contains(&"read_file".to_string()));
    assert!(!child_tool_names.contains(&"write_file".to_string()));
    assert!(!child_tool_names.contains(&"run_command".to_string()));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cli_ssh_mcp_wiring_for_claude_codex_and_prompt() {
    let dir = temp_dir("mcp-wire");
    let ep = SshMcpEndpoint {
        url: "http://127.0.0.1:7410/mcp/ssh".into(),
        bearer_token: "tok-123".into(),
    };
    let mut req = request(
        provider(ProviderKind::ClaudeCli, None, None),
        &dir,
        PermissionMode::FullAccess,
        "install fastfetch",
    );
    req.ssh_mcp = Some(ep);
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let ctx = TurnCtx::new(
        req,
        tx,
        Arc::new(AutoApprove),
        cancel_rx,
        reqwest::Client::new(),
        vec![],
    );
    let c_args = cli::claude_args(&ctx);
    let cfg_idx = c_args.iter().position(|a| a == "--mcp-config").expect("--mcp-config present");
    assert!(c_args[cfg_idx + 1].contains("http://127.0.0.1:7410/mcp/ssh"));
    assert!(c_args[cfg_idx + 1].contains("Bearer tok-123"));
    assert!(c_args.iter().any(|a| a == "mcp__star-ssh__*"));

    let x_args = cli::codex_args(&ctx);
    assert!(x_args.iter().any(|a| a.contains("mcp_servers.star_ssh.url=")));
    assert!(x_args.iter().any(|a| a.contains("STAR_SSH_MCP_TOKEN")));

    let prompt = cli::cli_prompt(&ctx, 10_000);
    assert!(prompt.contains("<star_code_ssh_tools>"));
    assert!(prompt.contains("ssh_install"));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn pure_chat_disables_tools_and_switches_prompts() {
    let dir = temp_dir("pure-chat");
    let p = provider(ProviderKind::OpenaiCompatible, None, Some("k"));
    let mut req = request(p, &dir, PermissionMode::FullAccess, "Explain quantum tunneling simply.");
    req.pure_chat = true;
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let ctx = TurnCtx::new(
        req,
        tx,
        Arc::new(AutoApprove),
        cancel_rx,
        reqwest::Client::new(),
        vec![],
    );
    let specs = tools::tool_specs_for(&ctx);
    assert_eq!(specs.len(), 1, "pure chat must expose only ask_question (zero coding tools)");
    assert_eq!(specs[0].name, tools::ASK_QUESTION);
    let sys = system_prompt(&ctx);
    assert!(sys.contains("Chat mode"));
    assert!(!sys.contains("edit_file"));
    assert!(!sys.contains("Working directory:"));
    let cli_p = cli::cli_prompt(&ctx, 10_000);
    assert!(cli_p.contains("<chat_mode>"));
    assert!(!cli_p.contains("<plan_mode>"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ask_question_parse_and_format_works() {
    let args = serde_json::json!({
        "questions": [{
            "question": "Pick a database",
            "options": ["(Recommended) SQLite", "PostgreSQL"],
            "is_multi_select": false
        }]
    });
    let parsed = tools::parse_question_items(&args).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].question, "Pick a database");
    assert_eq!(parsed[0].options.len(), 2);

    let formatted = tools::format_question_answers(&star_protocol::AnswerQuestionRequest {
        answers: vec![star_protocol::QuestionAnswerItem {
            question: "Pick a database".into(),
            selected: vec!["SQLite".into()],
            custom_text: None,
        }],
        dismissed: false,
    });
    assert!(formatted.contains("Pick a database -> SQLite"));

    let dismissed = tools::format_question_answers(&star_protocol::AnswerQuestionRequest {
        answers: vec![],
        dismissed: true,
    });
    assert!(dismissed.contains("dismissed"));
}

/// Manual smoke test against locally installed CLIs:
/// `cargo test -p star-providers -- --ignored --nocapture local_cli_probe`
#[tokio::test]
#[ignore]
async fn local_cli_probe() {
    for kind in [
        ProviderKind::ClaudeCli,
        ProviderKind::CodexCli,
        ProviderKind::OpencodeCli,
        ProviderKind::AntigravityCli,
    ] {
        let p = provider(kind.clone(), None, None);
        let resolved = discovery::default_command(&kind).and_then(resolve_command);
        let r = ProviderRunner::probe_provider(&p).await;
        println!("{kind:?}: resolved={resolved:?}\n    ok={} detail={}", r.ok, r.detail);
    }
}
