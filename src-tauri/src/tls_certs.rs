use base64::{engine::general_purpose, Engine as _};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use crate::credentials::app_data_dir;

const MAX_CA_FILE_BYTES: u64 = 4 * 1024 * 1024;
const BUNDLE_FILENAME: &str = "zsd-ca-bundle.pem";

#[derive(Debug, Clone)]
pub struct CaBundleInfo {
    pub path: PathBuf,
    pub cert_count: usize,
    pub webpki_count: usize,
    pub native_count: usize,
    pub extra_count: usize,
    pub custom_loaded: usize,
}

static CA_CACHE: OnceLock<Mutex<Option<(Option<String>, CaBundleInfo)>>> = OnceLock::new();

pub fn invalidate_ca_bundle_cache() {
    if let Some(lock) = CA_CACHE.get() {
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }
}

pub fn is_tls_cert_error(msg: &str) -> bool {
    let lc = msg.to_ascii_lowercase();
    lc.contains("x509:")
        || lc.contains("unknown authority")
        || lc.contains("tls: failed to verify certificate")
        || lc.contains("certificate signed by")
        || lc.contains("certificate verify failed")
}

pub fn parse_pem_certs_to_der(raw: &str) -> Vec<Vec<u8>> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let mut certs = Vec::new();
    let mut rest = raw;

    while let Some(start_idx) = rest.find(BEGIN) {
        let after_begin = &rest[start_idx + BEGIN.len()..];
        let Some(end_idx) = after_begin.find(END) else {
            break;
        };
        let b64_block: String = after_begin[..end_idx]
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        if !b64_block.is_empty() {
            if let Ok(der) = general_purpose::STANDARD.decode(&b64_block) {
                if der.len() >= 64 && der[0] == 0x30 {
                    certs.push(der);
                }
            }
        }
        rest = &after_begin[end_idx + END.len()..];
    }

    certs
}

pub fn parse_custom_ca_file(path: &Path) -> Result<Vec<Vec<u8>>, String> {
    let meta = fs::metadata(path)
        .map_err(|e| format!("Không đọc được tệp chứng chỉ CA '{}': {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("Đường dẫn CA không phải tệp hợp lệ: {}", path.display()));
    }
    if meta.len() > MAX_CA_FILE_BYTES {
        return Err(format!(
            "Tệp chứng chỉ CA quá lớn (> 4 MB): {}",
            path.display()
        ));
    }
    let bytes = fs::read(path)
        .map_err(|e| format!("Không đọc được tệp chứng chỉ CA '{}': {e}", path.display()))?;
    if bytes.is_empty() {
        return Err(format!("Tệp chứng chỉ CA trống: {}", path.display()));
    }
    let text = String::from_utf8_lossy(&bytes);
    if text.contains("-----BEGIN CERTIFICATE-----") {
        let parsed = parse_pem_certs_to_der(&text);
        if parsed.is_empty() {
            return Err(format!(
                "Không tìm thấy block PEM CERTIFICATE hợp lệ trong '{}'.",
                path.display()
            ));
        }
        return Ok(parsed);
    }
    // Single binary DER X.509 certificate starts with ASN.1 SEQUENCE (0x30)
    if bytes.len() >= 64 && bytes[0] == 0x30 {
        return Ok(vec![bytes]);
    }
    Err(format!(
        "Định dạng chứng chỉ CA không hợp lệ (hỗ trợ .pem / .crt / .cer dạng PEM hoặc DER): {}",
        path.display()
    ))
}

pub fn encode_der_to_pem(der: &[u8]) -> String {
    let b64 = general_purpose::STANDARD.encode(der);
    let mut out = String::with_capacity(b64.len() + 64);
    out.push_str("-----BEGIN CERTIFICATE-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("-----END CERTIFICATE-----\n");
    out
}

fn push_unique_der(seen: &mut HashSet<Vec<u8>>, out: &mut Vec<Vec<u8>>, der: Vec<u8>) -> bool {
    if der.len() < 32 || der[0] != 0x30 {
        return false;
    }
    if seen.insert(der.clone()) {
        out.push(der);
        true
    } else {
        false
    }
}

fn read_pem_file_best_effort(path: &Path) -> Vec<Vec<u8>> {
    let Ok(meta) = fs::metadata(path) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_CA_FILE_BYTES {
        return Vec::new();
    }
    let Ok(raw) = fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&raw);
    if text.contains("-----BEGIN CERTIFICATE-----") {
        parse_pem_certs_to_der(&text)
    } else {
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
fn collect_windows_extra_roots(seen: &mut HashSet<Vec<u8>>, out: &mut Vec<Vec<u8>>) -> usize {
    use windows::core::w;
    use windows::Win32::Security::Cryptography::{
        CertCloseStore, CertEnumCertificatesInStore, CertOpenSystemStoreW, CERT_CONTEXT,
    };

    let mut added = 0usize;
    for store_name in [w!("ROOT"), w!("AuthRoot")] {
        let Ok(store) = (unsafe { CertOpenSystemStoreW(None, store_name) }) else {
            continue;
        };
        let mut prev: Option<*const CERT_CONTEXT> = None;
        loop {
            let ctx = unsafe { CertEnumCertificatesInStore(store, prev) };
            if ctx.is_null() {
                break;
            }
            let der = unsafe {
                let c = &*ctx;
                if c.pbCertEncoded.is_null() || c.cbCertEncoded == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(c.pbCertEncoded, c.cbCertEncoded as usize).to_vec()
                }
            };
            if push_unique_der(seen, out, der) {
                added += 1;
            }
            prev = Some(ctx as *const CERT_CONTEXT);
        }
        unsafe {
            let _ = CertCloseStore(Some(store), 0);
        }
    }
    added
}

#[cfg(not(target_os = "windows"))]
fn collect_windows_extra_roots(_seen: &mut HashSet<Vec<u8>>, _out: &mut Vec<Vec<u8>>) -> usize {
    0
}

fn write_bundle_if_changed(path: &Path, pem_bytes: &[u8]) -> Result<(), String> {
    if let Ok(existing) = fs::read(path) {
        if existing == pem_bytes {
            return Ok(());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Không tạo được thư mục lưu CA bundle: {e}"))?;
    }
    let tmp = path.with_extension(format!("pem.tmp.{}", std::process::id()));
    fs::write(&tmp, pem_bytes)
        .map_err(|e| format!("Không ghi được tệp tạm CA bundle: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, path)
        .map_err(|e| format!("Không cập nhật được CA bundle '{}': {e}", path.display()))?;
    Ok(())
}

pub fn build_merged_ca_bundle_to_path(
    bundle_path: &Path,
    custom_ca_path: Option<&str>,
) -> Result<CaBundleInfo, String> {
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut ders: Vec<Vec<u8>> = Vec::new();

    let mut webpki_count = 0usize;
    for cert in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
        if push_unique_der(&mut seen, &mut ders, cert.as_ref().to_vec()) {
            webpki_count += 1;
        }
    }

    let mut native_count = 0usize;
    let native_res = rustls_native_certs::load_native_certs();
    for cert in native_res.certs {
        if push_unique_der(&mut seen, &mut ders, cert.as_ref().to_vec()) {
            native_count += 1;
        }
    }

    let mut extra_count = collect_windows_extra_roots(&mut seen, &mut ders);

    #[cfg(target_os = "macos")]
    {
        for der in read_pem_file_best_effort(Path::new("/etc/ssl/cert.pem")) {
            if push_unique_der(&mut seen, &mut ders, der) {
                extra_count += 1;
            }
        }
    }

    for env_key in [
        "SSL_CERT_FILE",
        "NODE_EXTRA_CA_CERTS",
        "CURL_CA_BUNDLE",
        "REQUESTS_CA_BUNDLE",
        "GIT_SSL_CAINFO",
    ] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = Path::new(trimmed);
            if p == bundle_path {
                continue;
            }
            for der in read_pem_file_best_effort(p) {
                if push_unique_der(&mut seen, &mut ders, der) {
                    extra_count += 1;
                }
            }
        }
    }

    let mut custom_loaded = 0usize;
    if let Some(custom) = custom_ca_path.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(custom_ders) = parse_custom_ca_file(Path::new(custom)) {
            for der in custom_ders {
                if push_unique_der(&mut seen, &mut ders, der) {
                    custom_loaded += 1;
                }
            }
        }
    }

    if ders.is_empty() {
        return Err("Không nạp được chứng chỉ gốc (Root CA) nào cho TLS.".to_string());
    }

    let mut pem_out = String::with_capacity(ders.len() * 1400);
    pem_out.push_str("# zSD merged CA bundle (Mozilla webpki + OS trust store + custom CA)\n");
    for der in &ders {
        pem_out.push_str(&encode_der_to_pem(der));
    }

    write_bundle_if_changed(bundle_path, pem_out.as_bytes())?;

    Ok(CaBundleInfo {
        path: bundle_path.to_path_buf(),
        cert_count: ders.len(),
        webpki_count,
        native_count,
        extra_count,
        custom_loaded,
    })
}

pub fn ensure_merged_ca_bundle(custom_ca_path: Option<&str>) -> Result<CaBundleInfo, String> {
    let custom_key = custom_ca_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let lock = CA_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = lock.lock() {
        if let Some((cached_key, cached_info)) = guard.as_ref() {
            if cached_key == &custom_key && cached_info.path.is_file() {
                return Ok(cached_info.clone());
            }
        }
    }

    let bundle_path = app_data_dir()?.join(BUNDLE_FILENAME);
    let info = build_merged_ca_bundle_to_path(&bundle_path, custom_key.as_deref())?;

    if let Ok(mut guard) = lock.lock() {
        *guard = Some((custom_key, info.clone()));
    }
    Ok(info)
}

pub fn apply_agy_tls_env(cmd: &mut Command, custom_ca_path: Option<&str>) {
    match ensure_merged_ca_bundle(custom_ca_path) {
        Ok(info) if info.cert_count > 0 => {
            cmd.env("SSL_CERT_FILE", &info.path);
            cmd.env_remove("SSL_CERT_DIR");
        }
        _ => {
            // Avoid leaving a broken/empty SSL_CERT_FILE inherited from parent shell/system
            let stale_or_missing = std::env::var("SSL_CERT_FILE")
                .ok()
                .map(|p| {
                    let trimmed = p.trim();
                    trimmed.is_empty()
                        || fs::metadata(trimmed)
                            .map(|m| !m.is_file() || m.len() == 0)
                            .unwrap_or(true)
                })
                .unwrap_or(false);
            if stale_or_missing {
                cmd.env_remove("SSL_CERT_FILE");
                cmd.env_remove("SSL_CERT_DIR");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tls_x509_errors_accurately() {
        assert!(is_tls_cert_error(
            r#"couldn't log in: token exchange failed: Post "https://oauth2.googleapis.com/token": tls: failed to verify certificate: x509: certificate signed by unknown authority"#
        ));
        assert!(is_tls_cert_error("CERTIFICATE VERIFY FAILED"));
        assert!(!is_tls_cert_error(
            r#"couldn't log in: token exchange failed: oauth2: "invalid_grant" "Malformed auth code.""#
        ));
    }

    #[test]
    fn builds_merged_ca_bundle_with_webpki_and_os_roots() {
        let dir = std::env::temp_dir().join(format!("zsd_tls_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let bundle = dir.join("test-ca-bundle.pem");
        let info = build_merged_ca_bundle_to_path(&bundle, None).expect("must build CA bundle");
        assert!(info.webpki_count >= 100);
        assert!(info.cert_count >= info.webpki_count);
        let content = fs::read_to_string(&bundle).unwrap();
        assert!(content.contains("-----BEGIN CERTIFICATE-----"));
        assert!(content.contains("-----END CERTIFICATE-----"));
        let reparsed = parse_pem_certs_to_der(&content);
        assert_eq!(reparsed.len(), info.cert_count);
        assert!(
            reparsed.iter().any(|der| der.windows(b"GTS Root R4".len()).any(|w| w == b"GTS Root R4")),
            "Merged CA bundle must contain Google Trust Services GTS Root R4"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_and_deduplicates_pem_and_der_custom_ca() {
        let sample_der = webpki_root_certs::TLS_SERVER_ROOT_CERTS[0].as_ref();
        let pem = format!("{}{}", encode_der_to_pem(sample_der), encode_der_to_pem(sample_der));
        let dir = std::env::temp_dir().join(format!("zsd_ca_parse_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);

        let pem_path = dir.join("corp.pem");
        fs::write(&pem_path, &pem).unwrap();
        let parsed_pem = parse_custom_ca_file(&pem_path).unwrap();
        assert_eq!(parsed_pem.len(), 2);

        let der_path = dir.join("corp.cer");
        fs::write(&der_path, sample_der).unwrap();
        let parsed_der = parse_custom_ca_file(&der_path).unwrap();
        assert_eq!(parsed_der.len(), 1);
        assert_eq!(parsed_der[0], sample_der);

        let bad_path = dir.join("bad.txt");
        fs::write(&bad_path, b"not a cert").unwrap();
        assert!(parse_custom_ca_file(&bad_path).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
