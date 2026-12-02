use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose, Engine as _};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

use crate::models::{NativeLoginStatus, StoredAccount, VaultFileData};

const MAX_CREDENTIAL_BYTES: usize = 64 * 1024;
const GO_KEYRING_B64_PREFIX: &str = "go-keyring-base64:";
const GO_KEYRING_HEX_PREFIX: &str = "go-keyring-encoded:";

#[derive(Debug, Serialize, Deserialize)]
struct EncryptedEnvelope {
    version: u8,
    nonce_b64: String,
    ciphertext_b64: String,
}

#[derive(Debug, Clone)]
pub struct NativeCredential {
    pub contents: String,
    pub email: Option<String>,
    pub auth_method: String,
    pub fingerprint: String,
    pub source: String,
}

pub const ACCOUNT_COLOR_IDS: [&str; 8] = [
    "cobalt", "emerald", "amber", "violet", "coral", "cyan", "magenta", "lime",
];

pub fn is_valid_account_color(color: &str) -> bool {
    ACCOUNT_COLOR_IDS.contains(&color)
}

pub fn next_account_color(accounts: &[StoredAccount]) -> String {
    for &c in &ACCOUNT_COLOR_IDS {
        if !accounts.iter().any(|a| a.color == c) {
            return c.to_string();
        }
    }
    ACCOUNT_COLOR_IDS[accounts.len() % ACCOUNT_COLOR_IDS.len()].to_string()
}

pub fn reorder_vault_accounts(vault: &mut VaultFileData, ordered_ids: &[String]) {
    let mut reordered = Vec::with_capacity(vault.accounts.len());
    let mut remaining = std::mem::take(&mut vault.accounts);
    for id in ordered_ids {
        if let Some(pos) = remaining.iter().position(|a| &a.id == id) {
            reordered.push(remaining.remove(pos));
        }
    }
    reordered.extend(remaining);
    vault.accounts = reordered;
}

pub fn app_data_dir() -> Result<PathBuf, String> {
    let base = dirs::config_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| "Cannot resolve user config directory".to_string())?;
    let dir = base.join("zSD");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create app data dir: {e}"))?;

    // One-time seamless migration from legacy agy-meter folder if zSD vault doesn't exist yet
    let legacy_dir = base.join("agy-meter");
    if legacy_dir.is_dir() && !dir.join("vault.enc").exists() && legacy_dir.join("vault.enc").exists() {
        for fname in ["vault.key", "vault.enc", "settings.json"] {
            let src = legacy_dir.join(fname);
            let dst = dir.join(fname);
            if src.is_file() && !dst.exists() {
                if let Ok(bytes) = fs::read(&src) {
                    let _ = write_private_file(&dst, &bytes);
                }
            }
        }
    }
    Ok(dir)
}

pub fn gemini_cli_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "Cannot resolve home directory".to_string())?;
    Ok(home.join(".gemini").join("antigravity-cli"))
}

pub fn claude_cli_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "Cannot resolve home directory".to_string())?;
    Ok(home.join(".claude"))
}

pub fn token_file_path() -> Result<PathBuf, String> {
    Ok(gemini_cli_dir()?.join("antigravity-oauth-token"))
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn decode_keyring_value(raw: &str) -> Result<String, String> {
    if raw.len() > MAX_CREDENTIAL_BYTES {
        return Err("Credential exceeds maximum allowed size".to_string());
    }
    let trimmed = raw.trim();
    if let Some(encoded) = trimmed.strip_prefix(GO_KEYRING_B64_PREFIX) {
        let bytes = general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|e| format!("Invalid go-keyring base64 payload: {e}"))?;
        let text = String::from_utf8(bytes)
            .map_err(|e| format!("Invalid UTF-8 in credential payload: {e}"))?;
        return Ok(text.trim_end_matches('\0').to_string());
    }
    if let Some(encoded) = trimmed.strip_prefix(GO_KEYRING_HEX_PREFIX) {
        let bytes = hex::decode(encoded.trim())
            .map_err(|e| format!("Invalid go-keyring hex payload: {e}"))?;
        let text = String::from_utf8(bytes)
            .map_err(|e| format!("Invalid UTF-8 in hex credential payload: {e}"))?;
        return Ok(text.trim_end_matches('\0').to_string());
    }
    Ok(trimmed.to_string())
}

pub fn encode_keyring_value(contents: &str) -> Result<String, String> {
    if contents.len() > MAX_CREDENTIAL_BYTES {
        return Err("Credential exceeds maximum allowed size".to_string());
    }
    Ok(format!(
        "{}{}",
        GO_KEYRING_B64_PREFIX,
        general_purpose::STANDARD.encode(contents.as_bytes())
    ))
}

pub fn parse_credential_metadata(contents: &str, source: &str) -> Result<NativeCredential, String> {
    let val: serde_json::Value = serde_json::from_str(contents.trim())
        .map_err(|e| format!("Invalid agy credential JSON: {e}"))?;
    let obj = val
        .as_object()
        .ok_or_else(|| "Credential JSON is not an object".to_string())?;

    let auth_method = obj
        .get("auth_method")
        .and_then(|v| v.as_str())
        .unwrap_or("consumer")
        .to_string();

    let mut email = obj
        .get("id_token_email")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if email.is_none() {
        if let Some(id_token) = obj.get("id_token").and_then(|v| v.as_str()) {
            email = decode_jwt_email(id_token);
        }
    }
    if email.is_none() {
        if let Some(id_token) = obj
            .get("token")
            .and_then(|t| t.get("id_token"))
            .and_then(|v| v.as_str())
        {
            email = decode_jwt_email(id_token);
        }
    }

    // Identity fingerprint based on refresh_token + email so rotated access_tokens still match the same account.
    let refresh_tok = obj
        .get("token")
        .and_then(|t| t.get("refresh_token"))
        .and_then(|v| v.as_str())
        .unwrap_or(contents.trim());
    let fp_basis = format!(
        "{}|{}",
        email.as_deref().unwrap_or(""),
        refresh_tok
    );

    Ok(NativeCredential {
        contents: contents.trim().to_string(),
        email,
        auth_method,
        fingerprint: sha256_hex(&fp_basis),
        source: source.to_string(),
    })
}

fn decode_jwt_email(jwt: &str) -> Option<String> {
    let mut parts = jwt.split('.');
    let _hdr = parts.next()?;
    let payload = parts.next()?;
    let _sig = parts.next()?;
    let bytes = general_purpose::URL_SAFE_NO_PAD.decode(payload).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let email = claims.get("email")?.as_str()?.trim();
    if email.is_empty() {
        None
    } else {
        Some(email.to_string())
    }
}

fn write_private_file(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create dir: {e}"))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, data).map_err(|e| format!("Failed to write temp file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path).map_err(|e| format!("Failed to replace file: {e}"))?;
    Ok(())
}

// --- OS-native agy credential read/write ---

#[cfg(target_os = "macos")]
fn read_macos_keychain() -> Result<Option<String>, String> {
    let output = std::process::Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", "gemini", "-a", "antigravity", "-w"])
        .output()
        .map_err(|e| format!("Failed to invoke security: {e}"))?;

    if output.status.success() {
        let raw = String::from_utf8_lossy(&output.stdout).to_string();
        let decoded = decode_keyring_value(&raw)?;
        return Ok(Some(decoded));
    }
    // Exit code 44 = errSecItemNotFound
    if output.status.code() == Some(44) {
        return Ok(None);
    }
    Ok(None)
}

#[cfg(target_os = "macos")]
fn write_macos_keychain(contents: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let encoded = encode_keyring_value(contents)?;
    let cmd_line = format!(
        "add-generic-password -U -s \"gemini\" -a \"antigravity\" -w {}\n",
        encoded
    );
    if cmd_line.len() > 4096 {
        return Err("Credential exceeds macOS security stdin buffer limit".to_string());
    }
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn security -i: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cmd_line.as_bytes())
            .map_err(|e| format!("Failed writing to security stdin: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting on security -i: {e}"))?;
    if !out.status.success() {
        return Err("macOS Keychain rejected credential update".to_string());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn read_windows_cred() -> Result<Option<String>, String> {
    use std::ptr;
    use windows_sys::Win32::Security::Credentials::{
        CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
    };

    let target: Vec<u16> = "gemini:antigravity\0".encode_utf16().collect();
    let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
    let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
    if ok == 0 {
        return Ok(None);
    }
    let result = unsafe {
        let cred = &*cred_ptr;
        if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            None
        } else {
            let slice =
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            let raw = String::from_utf8_lossy(slice).to_string();
            decode_keyring_value(&raw).ok()
        }
    };
    unsafe { CredFree(cred_ptr as *const _) };
    Ok(result)
}

#[cfg(target_os = "windows")]
fn write_windows_cred(contents: &str) -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::Security::Credentials::{
        CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    let mut target: Vec<u16> = "gemini:antigravity\0".encode_utf16().collect();
    let encoded = encode_keyring_value(contents)?;
    let mut blob = encoded.into_bytes();
    let mut cred = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: ptr::null_mut(),
        LastWritten: unsafe { std::mem::zeroed() },
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: ptr::null_mut(),
        TargetAlias: ptr::null_mut(),
        UserName: ptr::null_mut(),
    };
    let ok = unsafe { CredWriteW(&mut cred, 0) };
    if ok == 0 {
        return Err("Windows Credential Manager failed to write gemini:antigravity".to_string());
    }
    Ok(())
}

pub fn read_file_agy_credential() -> Result<Option<NativeCredential>, String> {
    let file_path = token_file_path()?;
    if file_path.exists() {
        let raw = fs::read_to_string(&file_path)
            .map_err(|e| format!("Cannot read agy token file: {e}"))?;
        let parsed = parse_credential_metadata(&raw, "file")?;
        return Ok(Some(parsed));
    }
    Ok(None)
}

pub fn read_native_agy_credential() -> Result<Option<NativeCredential>, String> {
    #[cfg(target_os = "macos")]
    {
        if let Some(kc) = read_macos_keychain()? {
            if let Ok(parsed) = parse_credential_metadata(&kc, "keychain") {
                return Ok(Some(parsed));
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(wc) = read_windows_cred()? {
            if let Ok(parsed) = parse_credential_metadata(&wc, "credential-manager") {
                return Ok(Some(parsed));
            }
        }
    }
    read_file_agy_credential()
}

pub fn write_native_agy_credential(contents: &str) -> Result<(), String> {
    // Validate JSON before touching active slot
    let _ = parse_credential_metadata(contents, "validate")?;
    let file_path = token_file_path()?;

    #[cfg(target_os = "macos")]
    {
        if read_macos_keychain()?.is_some() {
            let _ = write_macos_keychain(contents);
        }
        write_private_file(&file_path, contents.as_bytes())?;
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        write_private_file(&file_path, contents.as_bytes())?;
        if read_windows_cred()?.is_some() {
            write_windows_cred(contents)?;
        } else {
            let _ = write_windows_cred(contents);
        }
        return Ok(());
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        write_private_file(&file_path, contents.as_bytes())?;
        Ok(())
    }
}

pub fn detect_native_login_status(vault: &VaultFileData) -> NativeLoginStatus {
    match read_native_agy_credential() {
        Ok(Some(cred)) => {
            let saved_id = vault
                .accounts
                .iter()
                .find(|a| {
                    a.fingerprint == cred.fingerprint
                        || (!a.email.is_empty()
                            && cred.email.as_deref() == Some(a.email.as_str()))
                })
                .map(|a| a.id.clone());
            NativeLoginStatus {
                signed_in: true,
                email: cred.email,
                auth_method: Some(cred.auth_method),
                source: cred.source,
                saved_account_id: saved_id,
            }
        }
        _ => NativeLoginStatus {
            signed_in: false,
            email: None,
            auth_method: None,
            source: "none".to_string(),
            saved_account_id: None,
        },
    }
}

// --- Encrypted Local Vault (AES-256-GCM) ---

fn get_or_create_master_key() -> Result<[u8; 32], String> {
    let key_path = app_data_dir()?.join("vault.key");
    if key_path.exists() {
        let hex_str = fs::read_to_string(&key_path)
            .map_err(|e| format!("Failed reading vault key: {e}"))?;
        let bytes = hex::decode(hex_str.trim())
            .map_err(|e| format!("Invalid vault key hex: {e}"))?;
        if bytes.len() == 32 {
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            return Ok(key);
        }
    }
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    write_private_file(&key_path, hex::encode(key).as_bytes())?;
    Ok(key)
}

pub fn load_vault() -> Result<VaultFileData, String> {
    let vault_path = app_data_dir()?.join("vault.enc");
    if !vault_path.exists() {
        return Ok(VaultFileData::default());
    }
    let raw = fs::read_to_string(&vault_path)
        .map_err(|e| format!("Failed to read encrypted vault: {e}"))?;
    let env: EncryptedEnvelope = serde_json::from_str(&raw)
        .map_err(|e| format!("Corrupted vault envelope: {e}"))?;
    let key = get_or_create_master_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    let nonce_bytes = general_purpose::STANDARD
        .decode(&env.nonce_b64)
        .map_err(|e| format!("Invalid vault nonce: {e}"))?;
    let ct = general_purpose::STANDARD
        .decode(&env.ciphertext_b64)
        .map_err(|e| format!("Invalid vault ciphertext: {e}"))?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let pt = cipher
        .decrypt(nonce, ct.as_ref())
        .map_err(|_| "Failed to decrypt account vault".to_string())?;
    let mut vault: VaultFileData = serde_json::from_slice(&pt)
        .map_err(|e| format!("Invalid vault JSON: {e}"))?;
    for idx in 0..vault.accounts.len() {
        if !is_valid_account_color(&vault.accounts[idx].color) {
            vault.accounts[idx].color =
                ACCOUNT_COLOR_IDS[idx % ACCOUNT_COLOR_IDS.len()].to_string();
        }
    }
    Ok(vault)
}

pub fn save_vault(vault: &VaultFileData) -> Result<(), String> {
    let key = get_or_create_master_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("Cipher init failed: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let pt = serde_json::to_vec(vault).map_err(|e| format!("Serialize vault failed: {e}"))?;
    let ct = cipher
        .encrypt(nonce, pt.as_ref())
        .map_err(|_| "Vault encryption failed".to_string())?;
    let env = EncryptedEnvelope {
        version: 1,
        nonce_b64: general_purpose::STANDARD.encode(nonce_bytes),
        ciphertext_b64: general_purpose::STANDARD.encode(ct),
    };
    let json = serde_json::to_string_pretty(&env).map_err(|e| format!("{e}"))?;
    let vault_path = app_data_dir()?.join("vault.enc");
    write_private_file(&vault_path, json.as_bytes())
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn capture_credential_into_vault(
    vault: &mut VaultFileData,
    cred: NativeCredential,
    custom_label: Option<String>,
) -> StoredAccount {
    let email = cred
        .email
        .clone()
        .unwrap_or_else(|| format!("account-{}", &cred.fingerprint[..6]));
    let ts = now_ms();

    if let Some(existing) = vault.accounts.iter_mut().find(|a| {
        a.fingerprint == cred.fingerprint || (!a.email.is_empty() && a.email == email)
    }) {
        existing.credentials_json = cred.contents;
        existing.fingerprint = cred.fingerprint;
        existing.auth_method = cred.auth_method;
        if let Some(lbl) = custom_label.filter(|s| !s.trim().is_empty()) {
            existing.label = lbl.trim().to_string();
        }
        existing.updated_at_ms = ts;
        let id = existing.id.clone();
        let cloned = existing.clone();
        vault.selected_account_id = Some(id);
        return cloned;
    }

    let id = format!("acc_{}", &sha256_hex(&format!("{email}:{ts}"))[..12]);
    let color = next_account_color(&vault.accounts);
    let label = custom_label
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| email.split('@').next().unwrap_or(&email).to_string());

    let account = StoredAccount {
        id: id.clone(),
        email,
        label,
        auth_method: cred.auth_method,
        color,
        credentials_json: cred.contents,
        fingerprint: cred.fingerprint,
        created_at_ms: ts,
        updated_at_ms: ts,
        last_quota: None,
    };
    vault.accounts.push(account.clone());
    vault.selected_account_id = Some(id);
    account
}

pub fn pick_newly_logged_in_credential(
    file_cred: Option<NativeCredential>,
    os_cred: Option<NativeCredential>,
    pre_file_fp: Option<&str>,
    pre_os_fp: Option<&str>,
) -> Option<NativeCredential> {
    // SSH_* headless sign-in writes to antigravity-oauth-token first; prefer changed file credential over stale CredMan/Keychain
    if let Some(ref fc) = file_cred {
        if pre_file_fp != Some(fc.fingerprint.as_str()) {
            return file_cred;
        }
    }
    if let Some(ref oc) = os_cred {
        if pre_os_fp != Some(oc.fingerprint.as_str()) {
            return os_cred;
        }
    }
    file_cred.or(os_cred)
}

pub fn capture_current_login_into_vault(
    vault: &mut VaultFileData,
    custom_label: Option<String>,
) -> Result<StoredAccount, String> {
    let cred = read_native_agy_credential()?
        .ok_or_else(|| "No active agy login found. Sign in with agy first.".to_string())?;
    Ok(capture_credential_into_vault(vault, cred, custom_label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_go_keyring_base64() {
        let sample = r#"{"auth_method":"consumer","id_token_email":"dev@example.com","token":{"refresh_token":"1//test"}}"#;
        let encoded = encode_keyring_value(sample).unwrap();
        assert!(encoded.starts_with("go-keyring-base64:"));
        let decoded = decode_keyring_value(&encoded).unwrap();
        assert_eq!(decoded, sample);
        let meta = parse_credential_metadata(&decoded, "keychain").unwrap();
        assert_eq!(meta.email.as_deref(), Some("dev@example.com"));
        assert_eq!(meta.auth_method, "consumer");
    }

    #[test]
    fn reorders_accounts_safely() {
        let mk = |id: &str, color: &str| StoredAccount {
            id: id.to_string(),
            email: format!("{id}@example.com"),
            label: id.to_string(),
            auth_method: "consumer".to_string(),
            color: color.to_string(),
            credentials_json: "{}".to_string(),
            fingerprint: id.to_string(),
            created_at_ms: 1,
            updated_at_ms: 1,
            last_quota: None,
        };
        let mut vault = VaultFileData {
            selected_account_id: Some("a".to_string()),
            accounts: vec![mk("a", "cobalt"), mk("b", "emerald"), mk("c", "amber")],
        };
        reorder_vault_accounts(&mut vault, &["c".to_string(), "a".to_string()]);
        let ids: Vec<&str> = vault.accounts.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);
    }

    #[test]
    fn prefers_changed_file_credential_over_stale_os_store() {
        let old_os = parse_credential_metadata(
            r#"{"auth_method":"consumer","id_token_email":"old@gmail.com","token":{"refresh_token":"1//old"}}"#,
            "credential-manager",
        )
        .unwrap();
        let new_file = parse_credential_metadata(
            r#"{"auth_method":"consumer","id_token_email":"new@gmail.com","token":{"refresh_token":"1//new"}}"#,
            "file",
        )
        .unwrap();
        let picked = pick_newly_logged_in_credential(
            Some(new_file),
            Some(old_os.clone()),
            Some(&old_os.fingerprint),
            Some(&old_os.fingerprint),
        )
        .unwrap();
        assert_eq!(picked.email.as_deref(), Some("new@gmail.com"));
        assert_eq!(picked.source, "file");
    }
}
