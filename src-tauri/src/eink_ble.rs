use crate::eink_renderer::PLANE_BYTES;
use crate::models::{EinkDeviceInfo, EinkScanResult};
use std::sync::atomic::{AtomicI16, AtomicI8, AtomicU16, Ordering};
use std::sync::Mutex;
use tokio::sync::Notify;
use uuid::Uuid;

pub const EPD_SERVICE_UUID: Uuid = Uuid::from_u128(0x62750001_d828_918d_fb46_b6c11c675aec);
pub const EPD_CHAR_UUID: Uuid = Uuid::from_u128(0x62750002_d828_918d_fb46_b6c11c675aec);
pub const EPD_VER_UUID: Uuid = Uuid::from_u128(0x62750003_d828_918d_fb46_b6c11c675aec);

pub const CMD_INIT: u8 = 0x01;
pub const CMD_REFRESH: u8 = 0x05;
pub const CMD_SET_TIME: u8 = 0x20;
pub const CMD_IMG_SLOT: u8 = 0x27;
pub const CMD_WRITE_IMG: u8 = 0x30;

#[derive(Debug, Clone)]
pub struct EinkPushReceipt {
    pub device_name: String,
    pub fw: Option<String>,
    pub mtu: u16,
    pub batt_mv: Option<u16>,
    pub temp_c: Option<i16>,
    pub duration_ms: u64,
}

pub fn classify_eink_device_name(name: &str) -> Option<&'static str> {
    let upper = name.to_ascii_uppercase();
    if upper.contains("DIY-2_13C") {
        Some("DIY-2_13C (252×120 BWR)")
    } else if upper.contains("DIY-2_13N") {
        Some("DIY-2_13N")
    } else if upper.contains("DIY-2_13") {
        Some("DIY-2_13")
    } else if upper.contains("DIY-2_9") {
        Some("DIY-2_9")
    } else if upper.contains("DIY-4_2") {
        Some("DIY-4_2")
    } else if upper.contains("DIY-7_") {
        Some("DIY-7.x")
    } else if upper.contains("DIY-10_2") {
        Some("DIY-10_2")
    } else if upper.contains("NRF_EPD_") {
        Some("EPD-nRF5")
    } else if upper.contains("DLG-CLOCK-") {
        Some("DLG-CLOCK")
    } else if upper.contains("DIY-") {
        Some("DIY E-Ink")
    } else {
        None
    }
}

/// Keeps only ASCII hex digits normalized to uppercase for MAC/UUID suffix matching.
pub fn normalize_hex_id(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Parses a full 48-bit BLE MAC address from inputs like `18BC5A7C2ABF`, `18:BC:5A:7C:2A:BF`,
/// `18-BC-5A-7C-2A-BF`, or `"DIY-2_13C-2ABF (18:BC:5A:7C:2A:BF)"`.
pub fn parse_full_mac_u64(input: &str) -> Option<u64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parse_token = |tok: &str| -> Option<u64> {
        if !tok
            .chars()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '-'))
        {
            return None;
        }
        let hex = normalize_hex_id(tok);
        if hex.len() != 12 || hex == "000000000000" {
            return None;
        }
        u64::from_str_radix(&hex, 16).ok()
    };

    if let Some(mac) = parse_token(trimmed) {
        return Some(mac);
    }

    for token in trimmed.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | ',')) {
        let tok = token.trim();
        if tok.is_empty() {
            continue;
        }
        if let Some(mac) = parse_token(tok) {
            return Some(mac);
        }
    }
    None
}

pub fn format_mac_u64(mac: u64) -> String {
    let bytes = mac.to_be_bytes();
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]
    )
}

/// Extracts UTF-8 local name from raw BLE advertisement DataSection (0x08 Shortened or 0x09 Complete Local Name).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn extract_local_name_from_ad_section(data_type: u8, bytes: &[u8]) -> Option<String> {
    if data_type != 0x08 && data_type != 0x09 {
        return None;
    }
    let clean = bytes.split(|&b| b == 0).next().unwrap_or(bytes);
    let txt = std::str::from_utf8(clean).ok()?.trim();
    if txt.is_empty() {
        None
    } else {
        Some(txt.to_string())
    }
}

/// Extracts a 4..=12 hex-char hardware suffix from queries like `DIY-2_13C-2ABF` or `AA:BB:2A:BF`.
pub fn extract_target_hex_suffix(query: &str) -> Option<String> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    if let Some(last) = q.rsplit(['-', '_']).next() {
        let trimmed = last.trim();
        if (4..=12).contains(&trimmed.len()) && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(trimmed.to_ascii_uppercase());
        }
    }
    if q.chars()
        .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '-' | ' '))
    {
        let hex = normalize_hex_id(q);
        if (4..=12).contains(&hex.len()) {
            return Some(hex);
        }
    }
    None
}

/// Matches a BLE peripheral against a user target query using ID, local name substring, or MAC suffix.
pub fn matches_target_query(query: &str, p_id: &str, p_addr: &str, p_name: Option<&str>) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    let q_up = q.to_ascii_uppercase();
    if p_id.eq_ignore_ascii_case(q) {
        return true;
    }
    if p_name
        .map(|n| n.to_ascii_uppercase().contains(&q_up))
        .unwrap_or(false)
    {
        return true;
    }
    if let Some(mac) = parse_full_mac_u64(q) {
        let target_hex = format!("{mac:012X}");
        let addr_hex = normalize_hex_id(p_addr);
        if !addr_hex.is_empty() && addr_hex == target_hex {
            return true;
        }
        let id_hex = normalize_hex_id(p_id);
        if id_hex == target_hex || id_hex.ends_with(&target_hex) {
            return true;
        }
    }
    if let Some(suffix) = extract_target_hex_suffix(q) {
        let addr_hex = normalize_hex_id(p_addr);
        if !addr_hex.is_empty() && addr_hex != "000000000000" && addr_hex.ends_with(&suffix) {
            return true;
        }
        let id_hex = normalize_hex_id(p_id);
        if id_hex.ends_with(&suffix) {
            return true;
        }
    }
    false
}

pub fn build_write_img_packet(is_bw: bool, offset: usize, chunk: &[u8]) -> Vec<u8> {
    let plane_bits = if is_bw { 0x0F } else { 0x00 };
    let seq_bits = if offset == 0 { 0x00 } else { 0xF0 };
    let mut pkt = Vec::with_capacity(2 + chunk.len());
    pkt.push(CMD_WRITE_IMG);
    pkt.push(plane_bits | seq_bits);
    pkt.extend_from_slice(chunk);
    pkt
}

pub fn build_set_time_payload(unix_secs: i64, tz_offset_hours: i8, mode: u8) -> Vec<u8> {
    let ts = (unix_secs + 10).max(0) as u32;
    let bytes = ts.to_be_bytes();
    vec![bytes[0], bytes[1], bytes[2], bytes[3], tz_offset_hours as u8, mode]
}

pub(crate) struct NotifyState {
    pub(crate) mtu: AtomicU16,
    pub(crate) fw: Mutex<Option<String>>,
    pub(crate) batt_mv: AtomicU16,
    pub(crate) temp_c: AtomicI16,
    pub(crate) img_rdy: AtomicI8, // 0 = waiting, 1 = rdy, -1 = err
    pub(crate) mtu_notify: Notify,
    pub(crate) img_notify: Notify,
}

impl NotifyState {
    pub(crate) fn new() -> Self {
        Self {
            mtu: AtomicU16::new(0),
            fw: Mutex::new(None),
            batt_mv: AtomicU16::new(0),
            temp_c: AtomicI16::new(i16::MIN),
            img_rdy: AtomicI8::new(0),
            mtu_notify: Notify::new(),
            img_notify: Notify::new(),
        }
    }

    pub(crate) fn ingest_bytes(&self, bytes: &[u8]) {
        let Ok(txt) = std::str::from_utf8(bytes) else {
            return;
        };
        let msg = txt.trim();
        if let Some(rest) = msg.strip_prefix("mtu=") {
            if let Ok(val) = rest.parse::<u16>() {
                self.mtu.store(val, Ordering::SeqCst);
                self.mtu_notify.notify_waiters();
            }
        } else if let Some(rest) = msg.strip_prefix("fw=") {
            if let Ok(mut guard) = self.fw.lock() {
                *guard = Some(rest.to_string());
            }
        } else if let Some(rest) = msg.strip_prefix("env=") {
            let mut parts = rest.split(',');
            if let Some(t_str) = parts.next() {
                if let Ok(t_val) = t_str.trim().parse::<i16>() {
                    self.temp_c.store(t_val, Ordering::SeqCst);
                }
            }
            if let Some(mv_str) = parts.next() {
                if let Ok(mv_val) = mv_str.trim().parse::<u16>() {
                    self.batt_mv.store(mv_val, Ordering::SeqCst);
                }
            }
        } else if msg == "img=rdy" {
            self.img_rdy.store(1, Ordering::SeqCst);
            self.img_notify.notify_waiters();
        } else if msg.starts_with("img=err") {
            self.img_rdy.store(-1, Ordering::SeqCst);
            self.img_notify.notify_waiters();
        }
    }
}

pub(crate) fn format_scan_diagnostic(
    devices: &[EinkDeviceInfo],
    total_ble_seen: usize,
    target: Option<&str>,
) -> String {
    if let Some(matched) = devices.iter().find(|d| d.matched_target) {
        format!(
            "Đã tìm thấy đích danh '{}' (quét thấy {} thiết bị BLE xung quanh).",
            matched.name, total_ble_seen
        )
    } else if !devices.is_empty() && target.is_none() {
        format!(
            "Tìm thấy {} thiết bị (tổng {} thiết bị BLE xung quanh).",
            devices.len(),
            total_ble_seen
        )
    } else if total_ble_seen == 0 {
        "Bluetooth đang bật nhưng chưa thu được quảng bá BLE nào (0 thiết bị). Hãy kiểm tra quyền Bluetooth cho zSD, đưa màn lại gần máy, hoặc dùng nút 'Cầu nối Chrome/Edge (Web BLE)' để kết nối & lưu mã MAC về zSD.".to_string()
    } else {
        let label = target.unwrap_or("DIY-2_13C");
        format!(
            "Đã quét thấy {total_ble_seen} thiết bị BLE nhưng chưa thấy '{label}'. Nếu elink-config đang nối hãy ngắt kết nối trước, bật 'Hiện tất cả BLE', hoặc bấm 'Cầu nối Chrome/Edge (Web BLE)' để kết nối ngay qua Chrome/Edge."
        )
    }
}

pub async fn scan_eink_devices_targeted(
    target_query: Option<&str>,
    include_all_ble: bool,
    timeout_secs: u64,
) -> Result<EinkScanResult, String> {
    #[cfg(target_os = "windows")]
    {
        return crate::eink_ble_win::scan_eink_devices_targeted(
            target_query,
            include_all_ble,
            timeout_secs,
        )
        .await;
    }
    #[cfg(not(target_os = "windows"))]
    {
        unix_ble::scan_eink_devices_targeted(target_query, include_all_ble, timeout_secs).await
    }
}

pub async fn push_frame_to_eink(
    device_id: &str,
    device_name: &str,
    bw_plane: &[u8],
    red_plane: &[u8],
    use_flash_slot: bool,
) -> Result<EinkPushReceipt, String> {
    if bw_plane.len() != PLANE_BYTES || red_plane.len() != PLANE_BYTES {
        return Err(format!(
            "Kích thước plane E-Ink không hợp lệ (cần {PLANE_BYTES} byte mỗi lớp)."
        ));
    }
    #[cfg(target_os = "windows")]
    {
        return crate::eink_ble_win::push_frame_to_eink(
            device_id,
            device_name,
            bw_plane,
            red_plane,
            use_flash_slot,
        )
        .await;
    }
    #[cfg(not(target_os = "windows"))]
    {
        unix_ble::push_frame_to_eink(device_id, device_name, bw_plane, red_plane, use_flash_slot)
            .await
    }
}

pub async fn sync_clock_mode_eink(
    device_id: &str,
    device_name: &str,
    mode: u8,
) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        return crate::eink_ble_win::sync_clock_mode_eink(device_id, device_name, mode).await;
    }
    #[cfg(not(target_os = "windows"))]
    {
        unix_ble::sync_clock_mode_eink(device_id, device_name, mode).await
    }
}

#[cfg(not(target_os = "windows"))]
mod unix_ble {
    use super::*;
    use btleplug::api::{
        Central, CentralEvent, CentralState, Manager as _, Peripheral as _, ScanFilter, WriteType,
    };
    use btleplug::platform::{Adapter, Manager, Peripheral};
    use chrono::{Local, Utc};
    use futures::StreamExt;
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    static CACHED_ADAPTER: OnceLock<tokio::sync::Mutex<Option<Adapter>>> = OnceLock::new();

    async fn reset_cached_adapter() {
        let lock = CACHED_ADAPTER.get_or_init(|| tokio::sync::Mutex::new(None));
        let mut guard = lock.lock().await;
        *guard = None;
    }

    async fn get_default_adapter() -> Result<Adapter, String> {
        let lock = CACHED_ADAPTER.get_or_init(|| tokio::sync::Mutex::new(None));
        let mut guard = lock.lock().await;
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }

        let manager = Manager::new().await.map_err(|e| {
            format!(
                "Không khởi tạo được Bluetooth LE (kiểm tra quyền Bluetooth cho zSD): {e}"
            )
        })?;
        let adapters = manager
            .adapters()
            .await
            .map_err(|e| format!("Không đọc được danh sách adapter Bluetooth: {e}"))?;
        if adapters.is_empty() {
            return Err("Không tìm thấy bộ thu phát Bluetooth LE đang bật trên máy.".to_string());
        }

        // Prefer an adapter that is already PoweredOn
        let mut chosen: Option<Adapter> = None;
        for candidate in &adapters {
            if matches!(candidate.adapter_state().await, Ok(CentralState::PoweredOn)) {
                chosen = Some(candidate.clone());
                break;
            }
        }
        let adapter = chosen.unwrap_or_else(|| adapters.into_iter().next().unwrap());
        *guard = Some(adapter.clone());
        Ok(adapter)
    }

    async fn ensure_adapter_powered_on(adapter: &Adapter) -> Result<String, String> {
        let deadline = Instant::now() + Duration::from_millis(2500);
        loop {
            match adapter.adapter_state().await {
                Ok(CentralState::PoweredOn) => return Ok("PoweredOn".to_string()),
                Ok(CentralState::PoweredOff) => {
                    reset_cached_adapter().await;
                    return Err("Bluetooth trên máy đang tắt. Hãy bật Bluetooth rồi quét lại.".to_string());
                }
                Ok(CentralState::Unknown) | Err(_) => {
                    if Instant::now() >= deadline {
                        reset_cached_adapter().await;
                        #[cfg(target_os = "macos")]
                        {
                            return Err("macOS chưa cấp quyền Bluetooth cho zSD (trạng thái Unknown/Unauthorized). Mở System Settings → Privacy & Security → Bluetooth → bật zSD (nếu vừa cập nhật app, tắt rồi bật lại quyền zSD) rồi mở lại app.".to_string());
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            return Err("Bộ thu phát Bluetooth LE chưa sẵn sàng (trạng thái Unknown). Kiểm tra Bluetooth trong Settings rồi thử lại.".to_string());
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            }
        }
    }

    fn usable_address_string(peripheral: &Peripheral) -> String {
        let s = peripheral.address().to_string();
        if s == "00:00:00:00:00:00" {
            String::new()
        } else {
            s
        }
    }

    async fn inspect_peripheral_props(
        peripheral: &Peripheral,
    ) -> (String, String, Option<String>, Option<i16>, Vec<Uuid>) {
        let p_id = peripheral.id().to_string();
        let p_addr = usable_address_string(peripheral);
        match peripheral.properties().await {
            Ok(Some(props)) => (
                p_id,
                p_addr,
                props.local_name.clone(),
                props.rssi,
                props.services.clone(),
            ),
            _ => (p_id, p_addr, None, None, Vec::new()),
        }
    }

    async fn collect_scan_snapshot(
        adapter: &Adapter,
        target: Option<&str>,
        include_all_ble: bool,
    ) -> (usize, Vec<EinkDeviceInfo>) {
        let Ok(peripherals) = adapter.peripherals().await else {
            return (0, Vec::new());
        };
        let total_seen = peripherals.len();
        let mut out = Vec::new();
        for p in peripherals {
            let (p_id, p_addr, local_name, rssi, services) = inspect_peripheral_props(&p).await;
            let name = local_name.as_deref().unwrap_or("").trim().to_string();
            let has_epd_svc = services.contains(&EPD_SERVICE_UUID);
            let kind_opt = classify_eink_device_name(&name);
            let matched_target = target
                .map(|q| {
                    matches_target_query(q, &p_id, &p_addr, (!name.is_empty()).then_some(name.as_str()))
                })
                .unwrap_or(false);

            let should_include =
                matched_target || kind_opt.is_some() || has_epd_svc || include_all_ble;
            if !should_include {
                continue;
            }

            let addr_or_id = if !p_addr.is_empty() {
                p_addr.clone()
            } else {
                p_id.chars().take(8).collect()
            };
            let display_name = if !name.is_empty() {
                name.clone()
            } else if matched_target {
                if let Some(q) = target {
                    format!("{q} ({addr_or_id})")
                } else {
                    format!("EPD-{addr_or_id}")
                }
            } else if has_epd_svc {
                format!("EPD-{addr_or_id}")
            } else {
                format!("BLE-{addr_or_id}")
            };

            let device_kind = if let Some(kind) = kind_opt {
                kind.to_string()
            } else if has_epd_svc {
                "EPD BLE".to_string()
            } else if matched_target {
                "Khớp mã mục tiêu".to_string()
            } else {
                "BLE khác".to_string()
            };

            out.push(EinkDeviceInfo {
                id: p_id,
                name: display_name,
                rssi,
                device_kind,
                address: p_addr,
                matched_target,
            });
        }

        out.sort_by(|a, b| {
            let a_213c = a.name.to_ascii_uppercase().contains("DIY-2_13C");
            let b_213c = b.name.to_ascii_uppercase().contains("DIY-2_13C");
            let a_known = a.device_kind != "BLE khác";
            let b_known = b.device_kind != "BLE khác";
            b.matched_target
                .cmp(&a.matched_target)
                .then_with(|| b_213c.cmp(&a_213c))
                .then_with(|| b_known.cmp(&a_known))
                .then_with(|| b.rssi.unwrap_or(-120).cmp(&a.rssi.unwrap_or(-120)))
                .then_with(|| a.name.cmp(&b.name))
        });

        if include_all_ble && out.len() > 40 {
            out.truncate(40);
        }
        (total_seen, out)
    }

    type CentralEventStream = std::pin::Pin<Box<dyn futures::Stream<Item = CentralEvent> + Send>>;

    async fn wait_for_scan_activity(
        events: &mut Option<CentralEventStream>,
        remaining: Duration,
    ) -> bool {
        let slice = remaining.min(Duration::from_millis(300));
        if slice.is_zero() {
            return false;
        }
        if let Some(stream) = events.as_mut() {
            match tokio::time::timeout(slice, stream.next()).await {
                Ok(Some(
                    CentralEvent::DeviceDiscovered(_)
                    | CentralEvent::DeviceUpdated(_)
                    | CentralEvent::ServicesAdvertisement { .. }
                    | CentralEvent::ManufacturerDataAdvertisement { .. }
                    | CentralEvent::ServiceDataAdvertisement { .. },
                )) => true,
                Ok(Some(_)) => false,
                Ok(None) => {
                    *events = None;
                    false
                }
                Err(_) => true,
            }
        } else {
            tokio::time::sleep(slice).await;
            true
        }
    }

    pub async fn scan_eink_devices_targeted(
        target_query: Option<&str>,
        include_all_ble: bool,
        timeout_secs: u64,
    ) -> Result<EinkScanResult, String> {
        let adapter = get_default_adapter().await?;
        let adapter_state = ensure_adapter_powered_on(&adapter).await?;
        let target = target_query.map(str::trim).filter(|s| !s.is_empty());

        let mut events = adapter.events().await.ok();
        if let Err(e) = adapter.start_scan(ScanFilter::default()).await {
            reset_cached_adapter().await;
            return Err(format!(
                "Không bắt đầu quét Bluetooth LE (kiểm tra quyền Bluetooth): {e}"
            ));
        }

        let deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(5, 20));
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            let check_now = wait_for_scan_activity(&mut events, rem).await;
            if check_now && target.is_some() && !include_all_ble {
                let (_, snap) = collect_scan_snapshot(&adapter, target, false).await;
                if snap.iter().any(|d| d.matched_target) {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    break;
                }
            }
        }

        let _ = adapter.stop_scan().await;
        let (total_ble_seen, devices) =
            collect_scan_snapshot(&adapter, target, include_all_ble).await;
        let diagnostic = format_scan_diagnostic(&devices, total_ble_seen, target);

        Ok(EinkScanResult {
            adapter_state,
            total_ble_seen,
            devices,
            diagnostic,
        })
    }

    async fn find_matching_peripheral(
        adapter: &Adapter,
        device_id: &str,
        device_name: &str,
    ) -> Option<(Peripheral, String)> {
        let list = adapter.peripherals().await.ok()?;
        for p in list {
            let (p_id, p_addr, p_name, _, _) = inspect_peripheral_props(&p).await;
            let hit_id = !device_id.trim().is_empty()
                && matches_target_query(device_id, &p_id, &p_addr, p_name.as_deref());
            let hit_name = !device_name.trim().is_empty()
                && matches_target_query(device_name, &p_id, &p_addr, p_name.as_deref());
            if hit_id || hit_name {
                let resolved = p_name
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| {
                        if !device_name.trim().is_empty() {
                            device_name.trim().to_string()
                        } else if !p_addr.is_empty() {
                            p_addr.clone()
                        } else {
                            p_id.clone()
                        }
                    });
                return Some((p, resolved));
            }
        }
        None
    }

    async fn find_target_peripheral(
        adapter: &Adapter,
        device_id: &str,
        device_name: &str,
    ) -> Result<(Peripheral, String), String> {
        let _ = ensure_adapter_powered_on(adapter).await?;

        if let Some(found) = find_matching_peripheral(adapter, device_id, device_name).await {
            return Ok(found);
        }

        let mut events = adapter.events().await.ok();
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(|e| format!("Không quét được thiết bị Bluetooth LE: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(14);
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            let check_now = wait_for_scan_activity(&mut events, rem).await;
            if check_now {
                if let Some(found) = find_matching_peripheral(adapter, device_id, device_name).await
                {
                    let _ = adapter.stop_scan().await;
                    return Ok(found);
                }
            }
        }

        let total_seen = adapter.peripherals().await.map(|v| v.len()).unwrap_or(0);
        let _ = adapter.stop_scan().await;
        let label = if !device_name.trim().is_empty() {
            device_name.trim()
        } else {
            device_id.trim()
        };
        Err(format!(
            "Không tìm thấy thiết bị E-Ink '{label}' (quét thấy {total_seen} thiết bị BLE). Kiểm tra pin, đưa màn lại gần máy, ngắt elink-config nếu đang mở, hoặc dùng 'Cầu nối Chrome/Edge (Web BLE)'."
        ))
    }

    async fn attach_notify_listener(peripheral: &Peripheral) -> Arc<NotifyState> {
        let state = Arc::new(NotifyState::new());
        let st_clone = state.clone();
        let stream_opt = peripheral.notifications().await.ok();
        if let Some(mut stream) = stream_opt {
            tokio::spawn(async move {
                while let Some(ev) = stream.next().await {
                    if ev.uuid != EPD_CHAR_UUID {
                        continue;
                    }
                    st_clone.ingest_bytes(&ev.value);
                }
            });
        }
        state
    }

    async fn write_cmd_with_timeout(
        peripheral: &Peripheral,
        chr: &btleplug::api::Characteristic,
        payload: &[u8],
        with_response: bool,
    ) -> Result<(), String> {
        let wt = if with_response {
            WriteType::WithResponse
        } else {
            WriteType::WithoutResponse
        };
        tokio::time::timeout(Duration::from_secs(8), peripheral.write(chr, payload, wt))
            .await
            .map_err(|_| {
                format!(
                    "Timeout ghi lệnh 0x{:02X} qua BLE",
                    payload.first().copied().unwrap_or(0)
                )
            })?
            .map_err(|e| format!("Lỗi ghi BLE: {e}"))
    }

    async fn stream_plane(
        peripheral: &Peripheral,
        chr: &btleplug::api::Characteristic,
        plane: &[u8],
        is_bw: bool,
        chunk_size: usize,
    ) -> Result<(), String> {
        const INTERLEAVED_ACK: usize = 4;
        let mut chunk_idx = 0usize;
        let mut no_reply_count = 0usize;
        let mut offset = 0usize;

        while offset < plane.len() {
            let end = (offset + chunk_size).min(plane.len());
            let pkt = build_write_img_packet(is_bw, offset, &plane[offset..end]);
            let use_reply = chunk_idx < 8 || no_reply_count == 0;

            let mut res = write_cmd_with_timeout(peripheral, chr, &pkt, use_reply).await;
            if res.is_err() {
                tokio::time::sleep(Duration::from_millis(250)).await;
                res = write_cmd_with_timeout(peripheral, chr, &pkt, true).await;
            }
            if res.is_err() {
                tokio::time::sleep(Duration::from_millis(500)).await;
                res = write_cmd_with_timeout(peripheral, chr, &pkt, true).await;
            }
            res.map_err(|e| {
                format!(
                    "Lỗi truyền lớp {} ở khối {}: {e}",
                    if is_bw { "BW" } else { "Red" },
                    chunk_idx + 1
                )
            })?;

            no_reply_count = if use_reply {
                INTERLEAVED_ACK
            } else {
                no_reply_count.saturating_sub(1)
            };
            chunk_idx += 1;
            offset = end;
        }

        Ok(())
    }

    pub async fn push_frame_to_eink(
        device_id: &str,
        device_name: &str,
        bw_plane: &[u8],
        red_plane: &[u8],
        use_flash_slot: bool,
    ) -> Result<EinkPushReceipt, String> {
        let started = Instant::now();
        let adapter = get_default_adapter().await?;
        let (peripheral, resolved_name) =
            find_target_peripheral(&adapter, device_id, device_name).await?;

        tokio::time::timeout(Duration::from_secs(12), peripheral.connect())
            .await
            .map_err(|_| "Quá thời gian kết nối Bluetooth LE với thiết bị E-Ink.".to_string())?
            .map_err(|e| format!("Không kết nối được với {resolved_name}: {e}"))?;

        let result: Result<EinkPushReceipt, String> = async {
            tokio::time::timeout(Duration::from_secs(10), peripheral.discover_services())
                .await
                .map_err(|_| "Timeout khám phá dịch vụ GATT trên thiết bị E-Ink.".to_string())?
                .map_err(|e| format!("Lỗi đọc GATT services: {e}"))?;

            let chars = peripheral.characteristics();
            let chr = chars
                .iter()
                .find(|c| c.uuid == EPD_CHAR_UUID)
                .cloned()
                .ok_or_else(|| "Thiết bị không có EPD Characteristic (62750002-...).".to_string())?;

            let mut fw_str: Option<String> = None;
            if let Some(ver_chr) = chars.iter().find(|c| c.uuid == EPD_VER_UUID) {
                if let Ok(Ok(ver_bytes)) =
                    tokio::time::timeout(Duration::from_millis(800), peripheral.read(ver_chr)).await
                {
                    if let Some(v0) = ver_bytes.first() {
                        fw_str = Some(format!("0x{v0:02x}"));
                    }
                }
            }

            let notify_state = attach_notify_listener(&peripheral).await;
            let _ = peripheral.subscribe(&chr).await;
            tokio::time::sleep(Duration::from_millis(120)).await;

            write_cmd_with_timeout(&peripheral, &chr, &[CMD_INIT], true).await?;
            let wait_mtu_deadline = Instant::now() + Duration::from_millis(1800);
            while notify_state.mtu.load(Ordering::SeqCst) == 0 && Instant::now() < wait_mtu_deadline
            {
                let rem = wait_mtu_deadline.saturating_duration_since(Instant::now());
                let _ = tokio::time::timeout(rem, notify_state.mtu_notify.notified()).await;
            }

            let raw_mtu = notify_state.mtu.load(Ordering::SeqCst);
            let effective_mtu = if raw_mtu > 0 { raw_mtu } else { 20 };
            let chunk_size = (effective_mtu.saturating_sub(2) as usize).clamp(18, 240);

            if use_flash_slot {
                notify_state.img_rdy.store(0, Ordering::SeqCst);
                write_cmd_with_timeout(&peripheral, &chr, &[CMD_IMG_SLOT, 0x01, 0x00], true).await?;
                let rdy_deadline = Instant::now() + Duration::from_millis(8000);
                while notify_state.img_rdy.load(Ordering::SeqCst) == 0
                    && Instant::now() < rdy_deadline
                {
                    let rem = rdy_deadline.saturating_duration_since(Instant::now());
                    let _ = tokio::time::timeout(rem, notify_state.img_notify.notified()).await;
                }
                if notify_state.img_rdy.load(Ordering::SeqCst) != 1 {
                    return Err("Thiết bị không phản hồi `img=rdy` sau khi mở khe flash.".to_string());
                }
            }

            stream_plane(&peripheral, &chr, bw_plane, true, chunk_size).await?;
            stream_plane(&peripheral, &chr, red_plane, false, chunk_size).await?;

            if use_flash_slot {
                write_cmd_with_timeout(&peripheral, &chr, &[CMD_IMG_SLOT, 0x02], true).await?;
            }

            write_cmd_with_timeout(&peripheral, &chr, &[CMD_REFRESH], true).await?;
            tokio::time::sleep(Duration::from_millis(300)).await;

            let fw_reported = notify_state
                .fw
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .or(fw_str);

            let raw_mv = notify_state.batt_mv.load(Ordering::SeqCst);
            let raw_tc = notify_state.temp_c.load(Ordering::SeqCst);

            Ok(EinkPushReceipt {
                device_name: resolved_name.clone(),
                fw: fw_reported,
                mtu: effective_mtu,
                batt_mv: (raw_mv > 0).then_some(raw_mv),
                temp_c: (raw_tc != i16::MIN).then_some(raw_tc),
                duration_ms: started.elapsed().as_millis() as u64,
            })
        }
        .await;

        let _ = peripheral.disconnect().await;
        result
    }

    pub async fn sync_clock_mode_eink(
        device_id: &str,
        device_name: &str,
        mode: u8,
    ) -> Result<String, String> {
        let adapter = get_default_adapter().await?;
        let (peripheral, resolved_name) =
            find_target_peripheral(&adapter, device_id, device_name).await?;

        tokio::time::timeout(Duration::from_secs(12), peripheral.connect())
            .await
            .map_err(|_| "Timeout kết nối BLE khi đồng bộ đồng hồ.".to_string())?
            .map_err(|e| format!("Không kết nối được với {resolved_name}: {e}"))?;

        let result: Result<String, String> = async {
            tokio::time::timeout(Duration::from_secs(10), peripheral.discover_services())
                .await
                .map_err(|_| "Timeout khám phá GATT services.".to_string())?
                .map_err(|e| format!("Lỗi GATT services: {e}"))?;

            let chr = peripheral
                .characteristics()
                .into_iter()
                .find(|c| c.uuid == EPD_CHAR_UUID)
                .ok_or_else(|| "Không tìm thấy EPD Characteristic.".to_string())?;

            let tz_hours = (Local::now().offset().local_minus_utc() / 3600) as i8;
            let args = build_set_time_payload(Utc::now().timestamp(), tz_hours, mode);
            let mut payload = Vec::with_capacity(1 + args.len());
            payload.push(CMD_SET_TIME);
            payload.extend_from_slice(&args);
            write_cmd_with_timeout(&peripheral, &chr, &payload, true).await?;
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok(format!(
                "Đã đồng bộ giờ & đưa {resolved_name} về chế độ gốc (Mode {mode})."
            ))
        }
        .await;

        let _ = peripheral.disconnect().await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_exact_write_img_headers_for_bw_and_red() {
        let pkt_bw_first = build_write_img_packet(true, 0, &[1, 2, 3]);
        assert_eq!(&pkt_bw_first[..2], &[CMD_WRITE_IMG, 0x0F]);
        assert_eq!(&pkt_bw_first[2..], &[1, 2, 3]);

        let pkt_bw_next = build_write_img_packet(true, 20, &[9]);
        assert_eq!(&pkt_bw_next[..2], &[CMD_WRITE_IMG, 0xFF]);

        let pkt_red_first = build_write_img_packet(false, 0, &[4, 5]);
        assert_eq!(&pkt_red_first[..2], &[CMD_WRITE_IMG, 0x00]);

        let pkt_red_next = build_write_img_packet(false, 18, &[6]);
        assert_eq!(&pkt_red_next[..2], &[CMD_WRITE_IMG, 0xF0]);
    }

    #[test]
    fn builds_set_time_payload_with_10s_lead_and_mode() {
        let p = build_set_time_payload(1_700_000_000, 7, 1);
        assert_eq!(p.len(), 6);
        let ts = u32::from_be_bytes([p[0], p[1], p[2], p[3]]);
        assert_eq!(ts, 1_700_000_010);
        assert_eq!(p[4], 7);
        assert_eq!(p[5], 1);
    }

    #[test]
    fn classifies_diy_213c_and_other_epd_prefixes() {
        assert_eq!(
            classify_eink_device_name("DIY-2_13C-A1B2"),
            Some("DIY-2_13C (252×120 BWR)")
        );
        assert_eq!(
            classify_eink_device_name("DA14585 [DIY-2_13C-2ABF]"),
            Some("DIY-2_13C (252×120 BWR)")
        );
        assert_eq!(
            classify_eink_device_name("DIY-2_13N-1234"),
            Some("DIY-2_13N")
        );
        assert_eq!(
            classify_eink_device_name("NRF_EPD_9988"),
            Some("EPD-nRF5")
        );
        assert_eq!(classify_eink_device_name("Unknown-BLE"), None);
    }

    #[test]
    fn parses_full_mac_and_ad_sections() {
        let mac = parse_full_mac_u64("18BC5A7C2ABF").unwrap();
        assert_eq!(mac, 0x18BC_5A7C_2ABF);
        assert_eq!(format_mac_u64(mac), "18:BC:5A:7C:2A:BF");
        assert_eq!(parse_full_mac_u64("18:bc:5a:7c:2a:bf"), Some(mac));
        assert_eq!(parse_full_mac_u64("18-BC-5A-7C-2A-BF"), Some(mac));
        assert_eq!(
            parse_full_mac_u64("DIY-2_13C-2ABF (18:BC:5A:7C:2A:BF)"),
            Some(mac)
        );
        assert_eq!(parse_full_mac_u64("00:00:00:00:00:00"), None);
        assert_eq!(parse_full_mac_u64("DIY-2_13C-2ABF"), None);

        assert_eq!(
            extract_local_name_from_ad_section(0x09, b"DIY-2_13C-2ABF\0"),
            Some("DIY-2_13C-2ABF".to_string())
        );
        assert_eq!(
            extract_local_name_from_ad_section(0x08, b"DIY-2_13C"),
            Some("DIY-2_13C".to_string())
        );
        assert_eq!(extract_local_name_from_ad_section(0xFF, b"DIY-2_13C"), None);
    }

    #[test]
    fn matches_target_by_name_mangled_name_and_mac_suffix() {
        assert_eq!(
            extract_target_hex_suffix("DIY-2_13C-2ABF").as_deref(),
            Some("2ABF")
        );
        assert_eq!(
            extract_target_hex_suffix("aa:bb:2a:bf").as_deref(),
            Some("AABB2ABF")
        );
        assert_eq!(extract_target_hex_suffix("   "), None);

        assert!(matches_target_query(
            "DIY-2_13C-2ABF",
            "id-1",
            "00:00:00:00:00:00",
            Some("DIY-2_13C-2ABF"),
        ));
        assert!(matches_target_query(
            "diy-2_13c-2abf",
            "id-1",
            "00:00:00:00:00:00",
            Some("DA14585 [DIY-2_13C-2ABF]"),
        ));
        assert!(matches_target_query(
            "DIY-2_13C-2ABF",
            "id-2",
            "11:22:33:44:2A:BF",
            None,
        ));
        assert!(matches_target_query(
            "18BC5A7C2ABF",
            "id-4",
            "18:BC:5A:7C:2A:BF",
            None,
        ));
        assert!(matches_target_query(
            "18:BC:5A:7C:2A:BF",
            "id-4",
            "18:BC:5A:7C:2A:BF",
            None,
        ));
        assert!(matches_target_query(
            "DIY-2_13C-2ABF",
            "id-4",
            "18:BC:5A:7C:2A:BF",
            None,
        ));
        assert!(!matches_target_query(
            "DIY-2_13C-2ABF",
            "id-3",
            "11:22:33:44:99:99",
            Some("Other-Device"),
        ));
    }
}
