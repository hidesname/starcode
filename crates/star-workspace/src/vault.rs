//! OS-native secure credential storage for Star Code.
//!
//! * On Windows: stores secrets in **Windows Credential Manager** (`CredWriteW` / `CredReadW` /
//!   `CredDeleteW`, `CRED_TYPE_GENERIC`, `CRED_PERSIST_LOCAL_MACHINE`), with transparent **Windows
//!   DPAPI** (`CryptProtectData` / `CryptUnprotectData`) support for secrets larger than the
//!   2,560-byte Credential Manager blob limit.
//! * On Unix/macOS: stores secrets in a user-private (`0600`) vault file under the app data dir.
//! * For unit tests: an isolated in-memory vault backend avoids touching the host OS keyring.

use anyhow::{Context, Result};
use base64::Engine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Prefix stored in SQLite when the real secret lives inside the OS credential vault.
pub const VAULT_SENTINEL: &str = "__star_vault__";
/// Prefix used when a large secret is stored as a DPAPI-protected ciphertext string.
pub const DPAPI_PREFIX: &str = "__star_dpapi__:";

const TARGET_PREFIX: &str = "StarCode:";
/// Windows Credential Manager caps `CredentialBlobSize` at 2560 bytes (`CRED_MAX_CREDENTIAL_BLOB_SIZE`).
#[cfg(target_os = "windows")]
const MAX_CREDMAN_BYTES: usize = 2400;

/// Abstraction over the OS credential store vs isolated in-memory test store.
#[derive(Clone)]
pub enum SecretVault {
    Os,
    Memory(Arc<Mutex<HashMap<String, String>>>),
}

impl std::fmt::Debug for SecretVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Os => f.write_str("SecretVault::Os"),
            Self::Memory(_) => f.write_str("SecretVault::Memory"),
        }
    }
}

impl SecretVault {
    pub fn os() -> Self {
        Self::Os
    }

    pub fn in_memory() -> Self {
        Self::Memory(Arc::new(Mutex::new(HashMap::new())))
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Memory(_) => "In-Memory Test Vault",
            Self::Os => {
                #[cfg(target_os = "windows")]
                {
                    "Windows Credential Manager"
                }
                #[cfg(not(target_os = "windows"))]
                {
                    "Private User Vault"
                }
            }
        }
    }

    /// Store a secret under `key`. Returns an optional database marker (`VAULT_SENTINEL` when
    /// stored in OS Credential Manager, or a `DPAPI_PREFIX` ciphertext string if larger than
    /// the Credential Manager blob cap on Windows).
    pub fn store(&self, key: &str, secret: &str) -> Result<String> {
        match self {
            Self::Memory(map) => {
                map.lock()
                    .map_err(|_| anyhow::anyhow!("vault lock poisoned"))?
                    .insert(key.to_string(), secret.to_string());
                Ok(VAULT_SENTINEL.to_string())
            }
            Self::Os => {
                #[cfg(target_os = "windows")]
                {
                    if secret.len() <= MAX_CREDMAN_BYTES {
                        win_cred::write(key, secret)?;
                        return Ok(VAULT_SENTINEL.to_string());
                    }
                    // Large OAuth token bundle: encrypt with current-user Windows DPAPI and clean
                    // up any prior small Credential Manager entry.
                    let _ = win_cred::delete(key);
                    let protected = win_cred::dpapi_protect(secret.as_bytes())?;
                    Ok(format!(
                        "{DPAPI_PREFIX}{}",
                        base64::engine::general_purpose::STANDARD.encode(protected)
                    ))
                }
                #[cfg(not(target_os = "windows"))]
                {
                    unix_vault::write(key, secret)?;
                    Ok(VAULT_SENTINEL.to_string())
                }
            }
        }
    }

    /// Load a secret given its `key` and the marker/legacy value persisted in SQLite.
    ///
    /// * If `db_value` is `VAULT_SENTINEL`, reads from the OS Credential Manager (or memory vault).
    /// * If `db_value` starts with `DPAPI_PREFIX`, decrypts via Windows DPAPI.
    /// * Otherwise treats `db_value` as a legacy plaintext value for seamless backward compatibility.
    pub fn load(&self, key: &str, db_value: Option<&str>) -> Result<Option<String>> {
        let Some(raw) = db_value.map(str::trim).filter(|s| !s.is_empty()) else {
            // Still check OS vault directly in case caller didn't pass a sentinel.
            return self.load_direct(key);
        };
        if raw == VAULT_SENTINEL {
            return self.load_direct(key);
        }
        if let Some(b64) = raw.strip_prefix(DPAPI_PREFIX) {
            #[cfg(target_os = "windows")]
            {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .context("decode DPAPI credential payload")?;
                let plain = win_cred::dpapi_unprotect(&bytes)?;
                let text = String::from_utf8(plain).context("credential is not valid UTF-8")?;
                return Ok(Some(text));
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = b64;
                return Ok(None);
            }
        }
        // Legacy plaintext row (migrated transparently on next save or startup migration).
        Ok(Some(raw.to_string()))
    }

    /// Read directly from the vault backend without inspecting a DB marker.
    pub fn load_direct(&self, key: &str) -> Result<Option<String>> {
        match self {
            Self::Memory(map) => Ok(map
                .lock()
                .map_err(|_| anyhow::anyhow!("vault lock poisoned"))?
                .get(key)
                .cloned()),
            Self::Os => {
                #[cfg(target_os = "windows")]
                {
                    win_cred::read(key)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    unix_vault::read(key)
                }
            }
        }
    }

    /// Delete a secret from the OS credential vault (idempotent if already absent).
    pub fn delete(&self, key: &str) -> Result<()> {
        match self {
            Self::Memory(map) => {
                map.lock()
                    .map_err(|_| anyhow::anyhow!("vault lock poisoned"))?
                    .remove(key);
                Ok(())
            }
            Self::Os => {
                #[cfg(target_os = "windows")]
                {
                    win_cred::delete(key)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    unix_vault::delete(key)
                }
            }
        }
    }
}

/// True when a stored DB string is already protected in the OS vault / DPAPI rather than plaintext.
pub fn is_protected_marker(val: &str) -> bool {
    val == VAULT_SENTINEL || val.starts_with(DPAPI_PREFIX)
}

#[cfg(target_os = "windows")]
mod win_cred {
    use super::TARGET_PREFIX;
    use anyhow::{Context, Result, anyhow};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, HLOCAL, LocalFree};
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use windows::core::{PCWSTR, PWSTR};

    fn wide_nul(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn target_name(key: &str) -> Vec<u16> {
        wide_nul(&format!("{TARGET_PREFIX}{key}"))
    }

    pub fn write(key: &str, secret: &str) -> Result<()> {
        let mut target = target_name(key);
        let mut user = wide_nul("StarCode");
        let mut blob = secret.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: if blob.is_empty() {
                std::ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(user.as_mut_ptr()),
            ..Default::default()
        };
        // SAFETY: All pointers remain valid for the duration of `CredWriteW`.
        unsafe { CredWriteW(&cred, 0) }.context("Windows Credential Manager CredWriteW failed")?;
        Ok(())
    }

    pub fn read(key: &str) -> Result<Option<String>> {
        let target = target_name(key);
        let mut ptr: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `target` is NUL-terminated; `ptr` is freed via `CredFree` on success.
        let res = unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut ptr) };
        if let Err(err) = res {
            if err.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(None);
            }
            return Err(err).context("Windows Credential Manager CredReadW failed");
        }
        if ptr.is_null() {
            return Ok(None);
        }
        let result = unsafe {
            let cred = &*ptr;
            let bytes = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(ptr as *const core::ffi::c_void);
            String::from_utf8(bytes).context("stored credential is not valid UTF-8")
        }?;
        Ok(Some(result))
    }

    pub fn delete(key: &str) -> Result<()> {
        let target = target_name(key);
        // SAFETY: `target` is NUL-terminated.
        let res = unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0)) };
        if let Err(err) = res {
            if err.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(());
            }
            return Err(err).context("Windows Credential Manager CredDeleteW failed");
        }
        Ok(())
    }

    pub fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>> {
        let mut input = plaintext.to_vec();
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: if input.is_empty() {
                std::ptr::null_mut()
            } else {
                input.as_mut_ptr()
            },
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `in_blob` lives for the call; `out_blob.pbData` is freed via `LocalFree`.
        unsafe {
            CryptProtectData(
                &in_blob,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        }
        .map_err(|e| anyhow!("Windows DPAPI CryptProtectData failed: {e}"))?;
        let out = unsafe {
            let slice = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize)
            };
            let v = slice.to_vec();
            if !out_blob.pbData.is_null() {
                let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut core::ffi::c_void)));
            }
            v
        };
        Ok(out)
    }

    pub fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>> {
        let mut input = ciphertext.to_vec();
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: if input.is_empty() {
                std::ptr::null_mut()
            } else {
                input.as_mut_ptr()
            },
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        // SAFETY: `in_blob` lives for the call; `out_blob.pbData` is freed via `LocalFree`.
        unsafe {
            CryptUnprotectData(
                &in_blob,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        }
        .map_err(|e| anyhow!("Windows DPAPI CryptUnprotectData failed: {e}"))?;
        let out = unsafe {
            let slice = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize)
            };
            let v = slice.to_vec();
            if !out_blob.pbData.is_null() {
                let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut core::ffi::c_void)));
            }
            v
        };
        Ok(out)
    }
}

#[cfg(not(target_os = "windows"))]
mod unix_vault {
    use anyhow::{Context, Result};
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn vault_path() -> Result<PathBuf> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
        Ok(home.join(".star-code").join("credentials.json"))
    }

    fn load_map() -> Result<HashMap<String, String>> {
        let path = vault_path()?;
        if !path.is_file() {
            return Ok(HashMap::new());
        }
        let text = std::fs::read_to_string(&path).context("read vault file")?;
        Ok(serde_json::from_str(&text).unwrap_or_default())
    }

    fn save_map(map: &HashMap<String, String>) -> Result<()> {
        let path = vault_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(map)?;
        std::fs::write(&path, data)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn write(key: &str, secret: &str) -> Result<()> {
        let mut map = load_map()?;
        map.insert(key.to_string(), secret.to_string());
        save_map(&map)
    }

    pub fn read(key: &str) -> Result<Option<String>> {
        Ok(load_map()?.get(key).cloned())
    }

    pub fn delete(key: &str) -> Result<()> {
        let mut map = load_map()?;
        if map.remove(key).is_some() {
            save_map(&map)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_vault_roundtrips_and_deletes() {
        let v = SecretVault::in_memory();
        let marker = v.store("provider:test", "sk-secret-123").unwrap();
        assert_eq!(marker, VAULT_SENTINEL);
        assert_eq!(
            v.load("provider:test", Some(&marker)).unwrap().as_deref(),
            Some("sk-secret-123")
        );
        v.delete("provider:test").unwrap();
        assert_eq!(v.load("provider:test", Some(&marker)).unwrap(), None);
    }

    #[test]
    fn os_vault_roundtrips_small_and_large_secrets_and_cleans_up() {
        let v = SecretVault::os();
        let k_small = format!("test-ephemeral-small-{}", uuid::Uuid::new_v4());
        let marker = v.store(&k_small, "sk-os-vault-check-42").unwrap();
        assert_eq!(
            v.load(&k_small, Some(&marker)).unwrap().as_deref(),
            Some("sk-os-vault-check-42")
        );
        v.delete(&k_small).unwrap();
        assert_eq!(v.load(&k_small, Some(&marker)).unwrap(), None);

        // Also test >2560 byte payload (exercises DPAPI on Windows).
        let k_large = format!("test-ephemeral-large-{}", uuid::Uuid::new_v4());
        let big = "x".repeat(4096);
        let big_marker = v.store(&k_large, &big).unwrap();
        assert_eq!(v.load(&k_large, Some(&big_marker)).unwrap().as_deref(), Some(big.as_str()));
        v.delete(&k_large).unwrap();
    }
}
