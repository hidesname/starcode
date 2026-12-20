//! Minimal, privacy-first anonymous telemetry client for Star Code.
//!
//! Sends ONLY non-PII install heartbeats (`installId`, `version`, `os`, `arch`, `channel`, `event`)
//! when enabled, strictly respecting the Settings opt-out toggle and the `DO_NOT_TRACK` env var.
//! Never collects usernames, hostnames, paths, prompts, models, API keys, or project names.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use star_protocol::{AppSettings, TelemetryPreview};

use crate::state::AppState;

/// Optional compile-time collector URL injected during official GitHub Actions release builds
/// via the `STAR_CODE_TELEMETRY_URL` repository secret. Remains `None` in public source builds.
const BUILD_TELEMETRY_URL: Option<&str> = option_env!("STAR_CODE_TELEMETRY_URL");

pub fn is_do_not_track() -> bool {
    if let Ok(v) = std::env::var("DO_NOT_TRACK") {
        let t = v.trim();
        if t == "1" || t.eq_ignore_ascii_case("true") {
            return true;
        }
    }
    if let Ok(v) = std::env::var("STAR_CODE_TELEMETRY") {
        let t = v.trim();
        if t == "0" || t.eq_ignore_ascii_case("false") || t.eq_ignore_ascii_case("off") {
            return true;
        }
    }
    false
}

/// Stable random anonymous UUID v4 stored in `<data_dir>/install-id.txt`.
pub fn load_or_create_install_id(data_dir: &Path) -> String {
    let path = data_dir.join("install-id.txt");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 16 && trimmed.len() <= 64 {
            return trimmed.to_string();
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(&path, &id);
    id
}

pub fn effective_endpoint(settings: &AppSettings) -> Option<String> {
    let custom = settings.telemetry_endpoint.trim().trim_end_matches('/');
    if !custom.is_empty() && (custom.starts_with("https://") || custom.starts_with("http://")) {
        return Some(custom.to_string());
    }
    if let Ok(env_url) = std::env::var("STAR_CODE_TELEMETRY_URL") {
        let trimmed = env_url.trim().trim_end_matches('/');
        if !trimmed.is_empty() && (trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            return Some(trimmed.to_string());
        }
    }
    BUILD_TELEMETRY_URL
        .map(|s| s.trim().trim_end_matches('/'))
        .filter(|s| !s.is_empty() && (s.starts_with("https://") || s.starts_with("http://")))
        .map(str::to_string)
}

pub fn build_payload(install_id: &str, settings: &AppSettings, event: &str) -> Value {
    let channel = if settings.update_channel.eq_ignore_ascii_case("nightly") {
        "nightly"
    } else {
        "stable"
    };
    json!({
        "installId": install_id,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "channel": channel,
        "event": event,
    })
}

pub fn preview(data_dir: &Path, settings: &AppSettings) -> TelemetryPreview {
    let dnt = is_do_not_track();
    let install_id = load_or_create_install_id(data_dir);
    let endpoint = effective_endpoint(settings);
    TelemetryPreview {
        enabled: settings.telemetry_enabled && !dnt,
        do_not_track: dnt,
        endpoint_configured: endpoint.is_some(),
        payload: build_payload(&install_id, settings, "heartbeat"),
        install_id,
        fields_explanation: vec![
            "installId — random local UUID (never tied to your name, email, or machine hostname)".into(),
            "version — Star Code app version (e.g. 0.2.0)".into(),
            "os & arch — operating system and CPU architecture (e.g. windows / x86_64)".into(),
            "channel — update channel (stable or nightly)".into(),
            "event — startup or periodic heartbeat (sent at most once every 6 hours)".into(),
        ],
    }
}

pub async fn send_ping_once(state: &AppState, event: &str) {
    if is_do_not_track() {
        return;
    }
    let Ok(settings) = state.store.get_settings() else {
        return;
    };
    if !settings.telemetry_enabled {
        return;
    }
    let Some(base) = effective_endpoint(&settings) else {
        return;
    };
    let install_id = load_or_create_install_id(&state.data_dir);
    let payload = build_payload(&install_id, &settings, event);
    let url = format!("{base}/v1/ping");
    let _ = state
        .runner
        .http_client()
        .post(&url)
        .timeout(Duration::from_secs(6))
        .json(&payload)
        .send()
        .await;
}

/// Non-blocking background loop: waits 8s after boot so startup stays instant, sends one
/// `"startup"` ping, then sends a silent `"heartbeat"` every 6 hours while running.
pub fn spawn_telemetry_loop(state: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(8)).await;
        send_ping_once(&state, "startup").await;
        let mut interval = tokio::time::interval(Duration::from_secs(6 * 3600));
        interval.tick().await;
        loop {
            interval.tick().await;
            send_ping_once(&state, "heartbeat").await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_payload_is_strictly_minimal_and_non_pii() {
        let tmp = std::env::temp_dir().join(format!("star-telem-{}", uuid::Uuid::new_v4().simple()));
        let settings = AppSettings::default();
        let prev = preview(&tmp, &settings);
        let obj = prev.payload.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["arch", "channel", "event", "installId", "os", "version"]);
        // Install ID persists stably across calls.
        let prev2 = preview(&tmp, &settings);
        assert_eq!(prev.install_id, prev2.install_id);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
