//! Provider connectivity probes (`POST /api/providers/{id}/test`).

use std::time::Duration;

use serde_json::Value;
use star_protocol::{ModelDescriptor, ProviderConfig, ProviderKind};

use crate::discovery::{default_command, is_local_url, resolve_command};
use crate::{ProbeResult, api_error_message, truncate};

const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

fn fail(detail: impl Into<String>) -> ProbeResult {
    ProbeResult { ok: false, detail: detail.into(), models: vec![] }
}

fn descriptor(id: &str, label: Option<&str>, context: Option<u64>) -> ModelDescriptor {
    ModelDescriptor {
        id: id.to_string(),
        label: label.filter(|l| !l.is_empty()).unwrap_or(id).to_string(),
        context_window: context,
        input_cost_per_m: None,
        output_cost_per_m: None,
        effort_levels: vec![],
        default_effort: None,
    }
}

/// Extract model descriptors from an OpenAI-compatible `/models` response
/// (`{"data":[{"id":..}]}`), also accepting Ollama's `{"models":[{"name":..}]}` and bare arrays.
pub fn parse_openai_models(v: &Value) -> Vec<ModelDescriptor> {
    let list = v
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| v.get("models").and_then(Value::as_array))
        .or_else(|| v.as_array());
    let mut out: Vec<ModelDescriptor> = list
        .map(|items| {
            items
                .iter()
                .filter_map(|m| {
                    let id = m
                        .get("id")
                        .or_else(|| m.get("name"))
                        .or_else(|| m.get("model"))
                        .and_then(Value::as_str)
                        .or_else(|| m.as_str())?;
                    let label = m.get("name").and_then(Value::as_str).filter(|n| *n != id);
                    let ctx = m
                        .get("context_length")
                        .or_else(|| m.get("context_window"))
                        .or_else(|| m.get("max_context_length"))
                        .and_then(Value::as_u64);
                    let mut d = descriptor(id, label, ctx);
                    // OpenRouter pricing is USD per token as strings.
                    if let Some(p) = m.get("pricing") {
                        let per_m = |k: &str| {
                            p.get(k)
                                .and_then(|x| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64()))
                                .map(|x| x * 1_000_000.0)
                        };
                        d.input_cost_per_m = per_m("prompt");
                        d.output_cost_per_m = per_m("completion");
                    }
                    Some(d)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

pub fn parse_anthropic_models(v: &Value) -> Vec<ModelDescriptor> {
    v.get("data")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|m| {
                    let id = m.get("id").and_then(Value::as_str)?;
                    Some(descriptor(id, m.get("display_name").and_then(Value::as_str), None))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_gemini_models(v: &Value) -> Vec<ModelDescriptor> {
    v.get("models")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|m| {
                    m.get("supportedGenerationMethods")
                        .and_then(Value::as_array)
                        .is_none_or(|methods| methods.iter().any(|x| x.as_str() == Some("generateContent")))
                })
                .filter_map(|m| {
                    let name = m.get("name").and_then(Value::as_str)?;
                    let id = name.strip_prefix("models/").unwrap_or(name);
                    Some(descriptor(
                        id,
                        m.get("displayName").and_then(Value::as_str),
                        m.get("inputTokenLimit").and_then(Value::as_u64),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Extract model descriptors from `agy models` stdout lines (`<id>\t<label>`), collapsing
/// per-effort variants (`gemini-4-neon-low/medium/high/xhigh`) into clean base models with
/// accurate `effort_levels`, while preserving rich metadata from existing configured models.
pub fn parse_agy_models(output: &str, existing: &[ModelDescriptor]) -> Vec<ModelDescriptor> {
    fn strip_effort_suffix(id: &str) -> (&str, Option<&'static str>) {
        for (suffix, effort) in [
            ("-xhigh", "Extra"),
            ("-high", "High"),
            ("-medium", "Medium"),
            ("-low", "Low"),
            ("-max", "Max"),
        ] {
            if let Some(base) = id.strip_suffix(suffix) {
                if !base.is_empty() {
                    return (base, Some(effort));
                }
            }
        }
        (id, None)
    }

    fn clean_label(raw: &str) -> String {
        let mut s = raw.trim().to_string();
        for tail in [" (XHigh)", " (High)", " (Medium)", " (Low)", " (Max)", " (Extra)"] {
            if let Some(stripped) = s.strip_suffix(tail) {
                s = stripped.trim().to_string();
                break;
            }
        }
        s
    }

    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, ModelDescriptor> = std::collections::HashMap::new();

    for line in output.lines() {
        let trimmed = line.trim().trim_start_matches(['-', '*', '•', ' ']);
        if trimmed.is_empty() {
            continue;
        }
        // Tab-separated (`id\tDisplay Name`) or whitespace-separated slug.
        let (first_part, rest_label) = match trimmed.split_once('\t') {
            Some((a, b)) => (a.trim(), Some(b.trim()).filter(|s| !s.is_empty())),
            None => (trimmed, None),
        };
        let token = first_part
            .split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == ':' || c == '|')
            .find(|tok| {
                tok.contains('-')
                    && tok.len() >= 5
                    && tok.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
                    && (tok.starts_with("gemini")
                        || tok.starts_with("claude")
                        || tok.starts_with("gpt")
                        || tok.starts_with("o3")
                        || tok.starts_with("o4")
                        || tok.starts_with("deepseek"))
            });
        let Some(raw_id) = token else { continue };
        let (base_id, effort) = strip_effort_suffix(raw_id);
        let entry = map.entry(base_id.to_string()).or_insert_with(|| {
            order.push(base_id.to_string());
            if let Some(known) = existing.iter().find(|m| m.id == base_id) {
                let mut m = known.clone();
                if effort.is_some() {
                    m.effort_levels.clear();
                }
                m
            } else {
                let label = rest_label.map(clean_label).filter(|l| !l.is_empty()).unwrap_or_else(|| base_id.to_string());
                ModelDescriptor {
                    id: base_id.to_string(),
                    label,
                    context_window: None,
                    input_cost_per_m: None,
                    output_cost_per_m: None,
                    effort_levels: Vec::new(),
                    default_effort: None,
                }
            }
        });
        if let Some(eff) = effort {
            if !entry.effort_levels.iter().any(|x| x == eff) {
                entry.effort_levels.push(eff.to_string());
            }
        }
    }

    let rank = |e: &str| match e {
        "Low" => 0,
        "Medium" => 1,
        "High" => 2,
        "Extra" => 3,
        "Max" => 4,
        _ => 5,
    };

    order
        .into_iter()
        .filter_map(|id| map.remove(&id))
        .map(|mut m| {
            if !m.effort_levels.is_empty() {
                m.effort_levels.sort_by_key(|e| rank(e));
                if m.default_effort.as_deref().is_none_or(|d| !m.effort_levels.iter().any(|x| x == d)) {
                    m.default_effort = if m.effort_levels.iter().any(|x| x == "High") {
                        Some("High".into())
                    } else {
                        m.effort_levels.last().cloned()
                    };
                }
            }
            m
        })
        .collect()
}

fn key(cfg: &ProviderConfig) -> Option<String> {
    cfg.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string)
}

fn base(cfg: &ProviderConfig) -> Option<String> {
    cfg.base_url.as_deref().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty())
}

async fn get_json(rb: reqwest::RequestBuilder, secret: Option<&str>) -> Result<Value, String> {
    let resp = rb.timeout(PROBE_TIMEOUT).send().await.map_err(|e| {
        let s = e.to_string();
        match secret {
            Some(k) => s.replace(k, "***"),
            None => s,
        }
    })?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("HTTP {}: {}", status.as_u16(), api_error_message(&text)));
    }
    serde_json::from_str(&text).map_err(|e| format!("invalid JSON response: {e}"))
}

pub(crate) async fn probe_provider(cfg: &ProviderConfig) -> ProbeResult {
    let http = crate::http_client();
    match cfg.kind {
        ProviderKind::OpenaiCompatible => {
            let Some(base) = base(cfg) else { return fail("Base URL is required") };
            let k = key(cfg);
            if k.is_none() && !is_local_url(&base) {
                return fail("API key is required for remote endpoints");
            }
            let mut rb = http.get(format!("{base}/models"));
            if let Some(k) = &k {
                rb = rb.bearer_auth(k);
            }
            for (hk, hv) in &cfg.headers {
                rb = rb.header(hk.as_str(), hv.as_str());
            }
            match get_json(rb, k.as_deref()).await {
                Ok(v) => {
                    let models = parse_openai_models(&v);
                    ProbeResult { ok: true, detail: format!("Connected to {base} · {} models available", models.len()), models }
                }
                Err(e) => fail(format!("{base}/models failed: {e}")),
            }
        }
        ProviderKind::Anthropic => {
            let Some(k) = key(cfg) else { return fail("API key is required") };
            let base = base(cfg).unwrap_or_else(|| "https://api.anthropic.com".into());
            let url = if base.ends_with("/v1") { format!("{base}/models") } else { format!("{base}/v1/models") };
            let mut rb = http.get(&url).header("x-api-key", &k).header("anthropic-version", "2023-06-01");
            for (hk, hv) in &cfg.headers {
                rb = rb.header(hk.as_str(), hv.as_str());
            }
            match get_json(rb, Some(&k)).await {
                Ok(v) => {
                    let models = parse_anthropic_models(&v);
                    ProbeResult { ok: true, detail: format!("API key valid · {} models available", models.len()), models }
                }
                Err(e) => fail(format!("Anthropic API check failed: {e}")),
            }
        }
        ProviderKind::Gemini => {
            let Some(k) = key(cfg) else { return fail("API key is required") };
            let base = base(cfg).unwrap_or_else(|| "https://generativelanguage.googleapis.com".into());
            let base = base.strip_suffix("/v1beta").unwrap_or(&base).to_string();
            let rb = http.get(format!("{base}/v1beta/models")).query(&[("key", k.as_str()), ("pageSize", "1000")]);
            match get_json(rb, Some(&k)).await {
                Ok(v) => {
                    let models = parse_gemini_models(&v);
                    ProbeResult { ok: true, detail: format!("API key valid · {} models available", models.len()), models }
                }
                Err(e) => fail(format!("Gemini API check failed: {e}")),
            }
        }
        ProviderKind::AntigravityCli => {
            let cmd = cfg
                .command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .or_else(|| default_command(&cfg.kind))
                .unwrap_or("agy");
            let Some(resolved) = resolve_command(cmd) else {
                return fail(format!("`{cmd}` was not found on PATH or in %LOCALAPPDATA%\\agy\\bin"));
            };
            let mut vc = crate::cli::command_for(&resolved, &["--version".to_string()]);
            vc.stdin(std::process::Stdio::null()).kill_on_drop(true);
            let ver = match tokio::time::timeout(PROBE_TIMEOUT, vc.output()).await {
                Err(_) => return fail(format!("`{cmd} --version` timed out")),
                Ok(Err(e)) => return fail(format!("failed to run {}: {e}", resolved.program.display())),
                Ok(Ok(out)) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("agy")
                    .to_string(),
                Ok(Ok(out)) => {
                    let err = String::from_utf8_lossy(&out.stderr);
                    return fail(format!("`{cmd} --version` exited with {}: {}", out.status, truncate(err.trim(), 300)));
                }
            };

            let mut mc = crate::cli::command_for(&resolved, &["models".to_string()]);
            mc.stdin(std::process::Stdio::null()).kill_on_drop(true);
            match tokio::time::timeout(Duration::from_secs(12), mc.output()).await {
                Ok(Ok(out)) => {
                    let combined = format!(
                        "{}\n{}",
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                    if !out.status.success() {
                        if combined.to_ascii_lowercase().contains("sign in") {
                            return ProbeResult {
                                ok: false,
                                detail: format!(
                                    "Antigravity CLI v{ver} found at {}, but not signed in yet — click Sign in with Google to connect your Google account.",
                                    resolved.found_at.display()
                                ),
                                models: cfg.models.clone(),
                            };
                        }
                        return fail(format!(
                            "agy v{ver} found, `agy models` failed: {}",
                            truncate(combined.trim(), 240)
                        ));
                    }
                    let discovered = parse_agy_models(&combined, &cfg.models);
                    let models = if discovered.is_empty() { cfg.models.clone() } else { discovered };
                    ProbeResult {
                        ok: true,
                        detail: format!(
                            "Antigravity CLI v{ver} signed in · {} models · {}",
                            models.len(),
                            resolved.found_at.display()
                        ),
                        models,
                    }
                }
                _ => ProbeResult {
                    ok: true,
                    detail: format!("Antigravity CLI v{ver} · {}", resolved.found_at.display()),
                    models: cfg.models.clone(),
                },
            }
        }
        ProviderKind::ClaudeCli | ProviderKind::CodexCli | ProviderKind::OpencodeCli => {
            let cmd = cfg
                .command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .or_else(|| default_command(&cfg.kind))
                .unwrap_or("");
            let Some(resolved) = resolve_command(cmd) else {
                return fail(format!("`{cmd}` was not found on PATH or in common install locations"));
            };
            let mut c = crate::cli::command_for(&resolved, &["--version".to_string()]);
            c.stdin(std::process::Stdio::null()).kill_on_drop(true);
            match tokio::time::timeout(PROBE_TIMEOUT, c.output()).await {
                Err(_) => fail(format!("`{cmd} --version` timed out")),
                Ok(Err(e)) => fail(format!("failed to run {}: {e}", resolved.program.display())),
                Ok(Ok(out)) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let first = stdout.lines().chain(stderr.lines()).map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
                    if out.status.success() {
                        ProbeResult {
                            ok: true,
                            detail: format!("{} · {}", truncate(first, 200), resolved.found_at.display()),
                            models: cfg.models.clone(),
                        }
                    } else {
                        fail(format!("`{cmd} --version` exited with {}: {}", out.status, truncate(first, 300)))
                    }
                }
            }
        }
        ProviderKind::AcpStdio => {
            let Some(cmd) = cfg.command.as_deref().map(str::trim).filter(|c| !c.is_empty()) else {
                return fail("ACP providers need a command");
            };
            let Some(resolved) = resolve_command(cmd) else {
                return fail(format!("`{cmd}` was not found on PATH or in common install locations"));
            };
            match crate::acp::probe_initialize(&resolved, &cfg.args, &cfg.headers).await {
                Ok(v) => {
                    let agent = v
                        .pointer("/agentInfo/title")
                        .or_else(|| v.pointer("/agentInfo/name"))
                        .and_then(Value::as_str)
                        .unwrap_or(cmd);
                    let version = v.get("protocolVersion").map(|p| p.to_string()).unwrap_or_else(|| "?".into());
                    ProbeResult {
                        ok: true,
                        detail: format!("{agent} speaks ACP (protocol v{version})"),
                        models: cfg.models.clone(),
                    }
                }
                Err(e) => fail(format!("ACP initialize failed: {e:#}")),
            }
        }
    }
}
