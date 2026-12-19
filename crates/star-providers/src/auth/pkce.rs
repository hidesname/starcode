//! RFC 7636 PKCE (`S256`) helpers, CSRF state tokens, and native browser launcher.

use anyhow::{Context, Result};
use base64::Engine;
use ring::digest;
use ring::rand::{SecureRandom, SystemRandom};

/// A freshly generated OAuth 2.0 PKCE + CSRF state bundle.
#[derive(Debug, Clone)]
pub struct PkceBundle {
    pub state: String,
    pub code_verifier: String,
    pub code_challenge: String,
}

impl PkceBundle {
    /// Generate a cryptographically random 32-byte PKCE verifier, its `S256` base64url challenge,
    /// and a 24-byte CSRF `state` token using the OS CSPRNG (`ring::rand::SystemRandom`).
    pub fn generate() -> Result<Self> {
        let rng = SystemRandom::new();
        let mut verifier_bytes = [0u8; 32];
        rng.fill(&mut verifier_bytes)
            .map_err(|_| anyhow::anyhow!("OS random generator failed for PKCE verifier"))?;
        let mut state_bytes = [0u8; 24];
        rng.fill(&mut state_bytes)
            .map_err(|_| anyhow::anyhow!("OS random generator failed for OAuth state"))?;

        let code_verifier = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(verifier_bytes);
        let code_challenge = s256_challenge(&code_verifier);
        let state = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(state_bytes);

        Ok(Self {
            state,
            code_verifier,
            code_challenge,
        })
    }
}

/// Compute RFC 7636 `S256` code challenge (`BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))`).
pub fn s256_challenge(verifier: &str) -> String {
    let hash = digest::digest(&digest::SHA256, verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash.as_ref())
}

/// Open an `https://` or `http://127.0.0.1` authorization URL in the user's default OS browser.
pub fn open_system_browser(url: &str) -> Result<()> {
    let parsed = url::Url::parse(url).with_context(|| format!("invalid auth URL: {url}"))?;
    match parsed.scheme() {
        "https" | "http" => {}
        other => anyhow::bail!("refusing to open non-HTTP(S) URL scheme: {other}"),
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", parsed.as_str()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("failed to launch Windows default browser")?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(parsed.as_str())
            .spawn()
            .context("failed to launch macOS default browser")?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(parsed.as_str())
            .spawn()
            .context("failed to launch default browser via xdg-open")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc7636_s256_test_vector_matches() {
        // RFC 7636 Appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(s256_challenge(verifier), expected);
    }

    #[test]
    fn generates_distinct_pkce_bundles() {
        let a = PkceBundle::generate().unwrap();
        let b = PkceBundle::generate().unwrap();
        assert_ne!(a.code_verifier, b.code_verifier);
        assert_ne!(a.state, b.state);
        assert_eq!(a.code_challenge, s256_challenge(&a.code_verifier));
        assert!(a.code_verifier.len() >= 43);
    }
}
