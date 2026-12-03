use crate::eink_renderer::PLANE_BYTES;
use crate::models::EinkDeviceInfo;
use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Adapter, Manager, Peripheral};
use chrono::{Local, Utc};
use futures::StreamExt;
use std::sync::atomic::{AtomicI16, AtomicI8, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
    if name.starts_with("DIY-2_13C-") {
        Some("DIY-2_13C (252×120 BWR)")
    } else if name.starts_with("DIY-2_13N-") {
        Some("DIY-2_13N")
    } else if name.starts_with("NRF_EPD_") {
        Some("EPD-nRF5")
    } else {
        None
    }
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

async fn get_default_adapter() -> Result<Adapter, String> {
    let manager = Manager::new().await.map_err(|e| {
        format!("Không khởi tạo được Bluetooth LE (kiểm tra quyền Bluetooth cho zSD): {e}")
    })?;
    let adapters = manager
        .adapters()
        .await
        .map_err(|e| format!("Không đọc được danh sách adapter Bluetooth: {e}"))?;
    adapters.into_iter().next().ok_or_else(|| {
        "Không tìm thấy bộ thu phát Bluetooth LE đang bật trên máy.".to_string()
    })
}

async fn collect_eink_candidates(adapter: &Adapter) -> Vec<EinkDeviceInfo> {
    let Ok(peripherals) = adapter.peripherals().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in peripherals {
        let Ok(Some(props)) = p.properties().await else {
            continue;
        };
        let name = props.local_name.clone().unwrap_or_default();
        let has_epd_svc = props.services.contains(&EPD_SERVICE_UUID);
        let kind_opt = classify_eink_device_name(&name);
        if kind_opt.is_none() && !has_epd_svc {
            continue;
        }
        let device_kind = kind_opt.unwrap_or("EPD BLE").to_string();
        let display_name = if name.is_empty() {
            format!("EPD-{}", p.address())
        } else {
            name
        };
        out.push(EinkDeviceInfo {
            id: p.id().to_string(),
            name: display_name,
            rssi: props.rssi,
            device_kind,
        });
    }
    out.sort_by(|a, b| {
        let a_213c = a.name.starts_with("DIY-2_13C-");
        let b_213c = b.name.starts_with("DIY-2_13C-");
        b_213c
            .cmp(&a_213c)
            .then_with(|| b.rssi.unwrap_or(-120).cmp(&a.rssi.unwrap_or(-120)))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

pub async fn scan_eink_devices(timeout_secs: u64) -> Result<Vec<EinkDeviceInfo>, String> {
    let adapter = get_default_adapter().await?;
    adapter
        .start_scan(ScanFilter::default())
        .await
        .map_err(|e| format!("Không bắt đầu quét Bluetooth LE (kiểm tra quyền Bluetooth): {e}"))?;
    tokio::time::sleep(Duration::from_secs(timeout_secs.clamp(2, 10))).await;
    let _ = adapter.stop_scan().await;
    Ok(collect_eink_candidates(&adapter).await)
}

async fn find_target_peripheral(
    adapter: &Adapter,
    device_id: &str,
    device_name: &str,
) -> Result<(Peripheral, String), String> {
    let matches_target = |p_id: &str, p_name: Option<&str>| -> bool {
        if !device_id.trim().is_empty() && p_id == device_id.trim() {
            return true;
        }
        if !device_name.trim().is_empty() {
            if let Some(n) = p_name {
                return n.eq_ignore_ascii_case(device_name.trim());
            }
        }
        false
    };

    if let Ok(cached) = adapter.peripherals().await {
        for p in cached {
            let p_id = p.id().to_string();
            let p_name = p
                .properties()
                .await
                .ok()
                .flatten()
                .and_then(|pr| pr.local_name);
            if matches_target(&p_id, p_name.as_deref()) {
                let resolved_name = p_name.unwrap_or_else(|| device_name.to_string());
                return Ok((p, resolved_name));
            }
        }
    }

    adapter
        .start_scan(ScanFilter::default())
        .await
        .map_err(|e| format!("Không quét được thiết bị Bluetooth LE: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Ok(list) = adapter.peripherals().await {
            for p in list {
                let p_id = p.id().to_string();
                let p_name = p
                    .properties()
                    .await
                    .ok()
                    .flatten()
                    .and_then(|pr| pr.local_name);
                if matches_target(&p_id, p_name.as_deref()) {
                    let _ = adapter.stop_scan().await;
                    let resolved_name = p_name.unwrap_or_else(|| device_name.to_string());
                    return Ok((p, resolved_name));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }

    let _ = adapter.stop_scan().await;
    let label = if !device_name.trim().is_empty() {
        device_name.trim()
    } else {
        device_id.trim()
    };
    Err(format!(
        "Không tìm thấy thiết bị E-Ink '{label}' (kiểm tra pin hoặc đưa màn lại gần máy)."
    ))
}

struct NotifyState {
    mtu: AtomicU16,
    fw: Mutex<Option<String>>,
    batt_mv: AtomicU16,
    temp_c: AtomicI16,
    img_rdy: AtomicI8, // 0 = waiting, 1 = rdy, -1 = err
    mtu_notify: Notify,
    img_notify: Notify,
}

fn attach_notify_listener(
    peripheral: &Peripheral,
) -> Arc<NotifyState> {
    let state = Arc::new(NotifyState {
        mtu: AtomicU16::new(0),
        fw: Mutex::new(None),
        batt_mv: AtomicU16::new(0),
        temp_c: AtomicI16::new(i16::MIN),
        img_rdy: AtomicI8::new(0),
        mtu_notify: Notify::new(),
        img_notify: Notify::new(),
    });
    let st_clone = state.clone();
    let p_clone = peripheral.clone();
    tokio::spawn(async move {
        let Ok(mut stream) = p_clone.notifications().await else {
            return;
        };
        while let Some(ev) = stream.next().await {
            if ev.uuid != EPD_CHAR_UUID {
                continue;
            }
            if let Ok(txt) = std::str::from_utf8(&ev.value) {
                let msg = txt.trim();
                if let Some(rest) = msg.strip_prefix("mtu=") {
                    if let Ok(val) = rest.parse::<u16>() {
                        st_clone.mtu.store(val, Ordering::SeqCst);
                        st_clone.mtu_notify.notify_waiters();
                    }
                } else if let Some(rest) = msg.strip_prefix("fw=") {
                    if let Ok(mut guard) = st_clone.fw.lock() {
                        *guard = Some(rest.to_string());
                    }
                } else if let Some(rest) = msg.strip_prefix("env=") {
                    let mut parts = rest.split(',');
                    if let Some(t_str) = parts.next() {
                        if let Ok(t_val) = t_str.trim().parse::<i16>() {
                            st_clone.temp_c.store(t_val, Ordering::SeqCst);
                        }
                    }
                    if let Some(mv_str) = parts.next() {
                        if let Ok(mv_val) = mv_str.trim().parse::<u16>() {
                            st_clone.batt_mv.store(mv_val, Ordering::SeqCst);
                        }
                    }
                } else if msg == "img=rdy" {
                    st_clone.img_rdy.store(1, Ordering::SeqCst);
                    st_clone.img_notify.notify_waiters();
                } else if msg.starts_with("img=err") {
                    st_clone.img_rdy.store(-1, Ordering::SeqCst);
                    st_clone.img_notify.notify_waiters();
                }
            }
        }
    });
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
        .map_err(|_| format!("Timeout ghi lệnh 0x{:02X} qua BLE", payload.first().copied().unwrap_or(0)))?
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
    if bw_plane.len() != PLANE_BYTES || red_plane.len() != PLANE_BYTES {
        return Err(format!(
            "Kích thước plane E-Ink không hợp lệ (cần {PLANE_BYTES} byte mỗi lớp)."
        ));
    }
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

        // Best-effort read firmware version byte from 62750003 if exposed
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

        let notify_state = attach_notify_listener(&peripheral);
        let _ = peripheral.subscribe(&chr).await;
        tokio::time::sleep(Duration::from_millis(120)).await;

        // Send INIT [0x01] and wait up to 1800ms for negotiated `mtu=<N>`
        write_cmd_with_timeout(&peripheral, &chr, &[CMD_INIT], true).await?;
        let wait_mtu_deadline = Instant::now() + Duration::from_millis(1800);
        while notify_state.mtu.load(Ordering::SeqCst) == 0 && Instant::now() < wait_mtu_deadline {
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
            while notify_state.img_rdy.load(Ordering::SeqCst) == 0 && Instant::now() < rdy_deadline {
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

    // Always disconnect so DA14585 enters deep sleep and preserves battery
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
            classify_eink_device_name("DIY-2_13N-1234"),
            Some("DIY-2_13N")
        );
        assert_eq!(
            classify_eink_device_name("NRF_EPD_9988"),
            Some("EPD-nRF5")
        );
        assert_eq!(classify_eink_device_name("Unknown-BLE"), None);
    }
}
