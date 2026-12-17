use crate::eink_ble::{
    build_set_time_payload, build_write_img_packet, classify_eink_device_name,
    extract_local_name_from_ad_section, format_mac_u64, format_scan_diagnostic,
    matches_target_query, parse_full_mac_u64, EinkPushReceipt, NotifyState, CMD_IMG_SLOT, CMD_INIT,
    CMD_REFRESH, CMD_SET_TIME, EPD_CHAR_UUID, EPD_SERVICE_UUID, EPD_VER_UUID,
};
use crate::models::{EinkDeviceInfo, EinkScanResult};
use chrono::{Local, Utc};
use std::collections::HashMap;
use std::future::IntoFuture;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use uuid::Uuid;
use windows::core::{GUID, Ref};
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEAdvertisementWatcherStoppedEventArgs, BluetoothLEScanningMode,
};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
    GattCommunicationStatus, GattDeviceService, GattSession, GattValueChangedEventArgs,
    GattWriteOption,
};
use windows::Devices::Bluetooth::{
    BluetoothAdapter, BluetoothCacheMode, BluetoothError, BluetoothLEDevice,
};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Radios::RadioState;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};

fn uuid_to_guid(uuid: Uuid) -> GUID {
    let (d1, d2, d3, d4) = uuid.as_fields();
    GUID::from_values(d1, d2, d3, *d4)
}

fn guid_to_uuid(guid: &GUID) -> Uuid {
    Uuid::from_fields(guid.data1, guid.data2, guid.data3, &guid.data4)
}

fn buffer_to_vec(buf: &IBuffer) -> Result<Vec<u8>, String> {
    let reader = DataReader::FromBuffer(buf).map_err(|e| format!("DataReader lỗi: {e}"))?;
    let len = reader
        .UnconsumedBufferLength()
        .map_err(|e| format!("UnconsumedBufferLength lỗi: {e}"))? as usize;
    let mut data = vec![0u8; len];
    if len > 0 {
        reader
            .ReadBytes(&mut data)
            .map_err(|e| format!("ReadBytes lỗi: {e}"))?;
    }
    Ok(data)
}

#[derive(Clone, Default)]
struct WinBleEntry {
    mac: u64,
    name: String,
    rssi: Option<i16>,
    has_epd_svc: bool,
}

async fn check_windows_bluetooth_ready() -> Result<String, String> {
    let op = BluetoothAdapter::GetDefaultAsync()
        .map_err(|e| format!("Không truy cập được Windows Bluetooth API: {e}"))?;
    let adapter = tokio::time::timeout(Duration::from_secs(3), op.into_future())
        .await
        .map_err(|_| "Timeout khi kiểm tra bộ thu phát Bluetooth trên Windows.".to_string())?
        .map_err(|_| {
            "Không tìm thấy bộ thu phát Bluetooth trên Windows. Hãy bật Bluetooth hoặc kiểm tra driver."
                .to_string()
        })?;

    let le_ok = adapter.IsLowEnergySupported().unwrap_or(false);
    if !le_ok {
        return Err("Adapter Bluetooth trên máy không hỗ trợ Bluetooth Low Energy (BLE).".to_string());
    }

    if let Ok(radio_op) = adapter.GetRadioAsync() {
        if let Ok(Ok(radio)) =
            tokio::time::timeout(Duration::from_secs(3), radio_op.into_future()).await
        {
            match radio.State() {
                Ok(RadioState::On) => return Ok("PoweredOn".to_string()),
                Ok(RadioState::Off) | Ok(RadioState::Disabled) => {
                    return Err(
                        "Bluetooth trên Windows đang tắt. Hãy bật Bluetooth trong Settings rồi quét lại."
                            .to_string(),
                    );
                }
                _ => {}
            }
        }
    }

    Ok("PoweredOn".to_string())
}

async fn enumerate_windows_ble_cache(
    entries: &Arc<Mutex<HashMap<u64, WinBleEntry>>>,
    target: Option<&str>,
    include_all_ble: bool,
) {
    let mut selectors = Vec::new();
    if let Ok(sel_unpaired) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(false) {
        selectors.push(sel_unpaired);
    }
    if let Ok(sel_paired) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true) {
        selectors.push(sel_paired);
    }

    for sel in selectors {
        let candidates: Vec<(windows::core::HSTRING, String)> = {
            let Ok(op) = DeviceInformation::FindAllAsyncAqsFilter(&sel) else {
                continue;
            };
            let Ok(Ok(col)) = tokio::time::timeout(Duration::from_secs(3), op.into_future()).await
            else {
                continue;
            };
            col.into_iter()
                .filter_map(|info| {
                    let name = info.Name().map(|h| h.to_string()).unwrap_or_default();
                    let name_trim = name.trim().to_string();
                    let is_relevant = !name_trim.is_empty()
                        && (classify_eink_device_name(&name_trim).is_some()
                            || target
                                .map(|q| matches_target_query(q, "", "", Some(&name_trim)))
                                .unwrap_or(false)
                            || include_all_ble);
                    if !is_relevant {
                        return None;
                    }
                    let dev_id = info.Id().ok()?;
                    Some((dev_id, name_trim))
                })
                .collect()
        };

        for (dev_id, name_trim) in candidates {
            let Ok(dev_op) = BluetoothLEDevice::FromIdAsync(&dev_id) else {
                continue;
            };
            let Ok(Ok(dev)) =
                tokio::time::timeout(Duration::from_millis(1500), dev_op.into_future()).await
            else {
                continue;
            };
            if let Ok(mac) = dev.BluetoothAddress() {
                if mac != 0 {
                    if let Ok(mut guard) = entries.lock() {
                        let e = guard.entry(mac).or_insert_with(|| WinBleEntry {
                            mac,
                            ..Default::default()
                        });
                        if e.name.is_empty() && !name_trim.is_empty() {
                            e.name = name_trim;
                        }
                    }
                }
            }
            let _ = dev.Close();
        }
    }
}

fn format_bt_error(err: BluetoothError) -> String {
    match err {
        BluetoothError::RadioNotAvailable => {
            "Bluetooth trên Windows chưa sẵn sàng hoặc đang tắt (RadioNotAvailable).".to_string()
        }
        BluetoothError::DisabledByPolicy => {
            "Bluetooth bị chặn bởi chính sách Windows (DisabledByPolicy) — thử dùng 'Cầu nối Chrome/Edge (Web BLE)'.".to_string()
        }
        BluetoothError::DisabledByUser => {
            "Bluetooth đang bị tắt bởi người dùng (DisabledByUser).".to_string()
        }
        BluetoothError::NotSupported => {
            "Adapter Bluetooth không hỗ trợ quét BLE chủ động (NotSupported).".to_string()
        }
        BluetoothError::ResourceInUse => {
            "Bộ thu phát Bluetooth đang bận (ResourceInUse). Hãy thử lại sau vài giây.".to_string()
        }
        other => format!("Bộ quét BLE Windows dừng với lỗi: {other:?}"),
    }
}

async fn run_winrt_advertisement_scan(
    timeout: Duration,
    target: Option<&str>,
    target_mac: Option<u64>,
    entries: Arc<Mutex<HashMap<u64, WinBleEntry>>>,
) -> Result<Option<BluetoothError>, String> {
    let watcher = BluetoothLEAdvertisementWatcher::new()
        .map_err(|e| format!("Không tạo được BLE Watcher trên Windows: {e}"))?;
    // CRITICAL: Do NOT call SetAllowExtendedAdvertisements(true) — legacy DA14585 advertisements
    // can be dropped on Windows BLE 4.x/USB adapters when extended scanning is forced.
    watcher
        .SetScanningMode(BluetoothLEScanningMode::Active)
        .map_err(|e| format!("Không bật được chế độ Active BLE Scan: {e}"))?;

    let match_notify = Arc::new(Notify::new());
    let stop_notify = Arc::new(Notify::new());
    let stop_error: Arc<Mutex<Option<BluetoothError>>> = Arc::new(Mutex::new(None));

    let (rx_tok, stop_tok) = {
        let entries_rx = entries.clone();
        let target_owned = target.map(|s| s.to_string());
        let match_notify_rx = match_notify.clone();

        let rx_handler: TypedEventHandler<
            BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementReceivedEventArgs,
        > = TypedEventHandler::new(move |_sender, args: Ref<BluetoothLEAdvertisementReceivedEventArgs>| {
            let Ok(args) = args.ok() else {
                return Ok(());
            };
            let Ok(mac) = args.BluetoothAddress() else {
                return Ok(());
            };
            if mac == 0 {
                return Ok(());
            }
            let rssi = args.RawSignalStrengthInDBm().ok();
            let mut local_name = String::new();
            let mut has_epd = false;

            if let Ok(adv) = args.Advertisement() {
                if let Ok(n) = adv.LocalName() {
                    local_name = n.to_string().trim().to_string();
                }
                if local_name.is_empty() {
                    if let Ok(sections) = adv.DataSections() {
                        for sec in sections {
                            if let (Ok(dt), Ok(buf)) = (sec.DataType(), sec.Data()) {
                                if let Ok(raw) = buffer_to_vec(&buf) {
                                    if let Some(parsed_name) =
                                        extract_local_name_from_ad_section(dt, &raw)
                                    {
                                        local_name = parsed_name;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                if let Ok(svcs) = adv.ServiceUuids() {
                    for g in svcs {
                        if guid_to_uuid(&g) == EPD_SERVICE_UUID {
                            has_epd = true;
                            break;
                        }
                    }
                }
            }

            let addr_str = format_mac_u64(mac);
            let mut is_match = target_mac == Some(mac);
            if !is_match {
                if let Some(ref q) = target_owned {
                    is_match = matches_target_query(
                        q,
                        &addr_str,
                        &addr_str,
                        (!local_name.is_empty()).then_some(local_name.as_str()),
                    );
                }
            }

            if let Ok(mut guard) = entries_rx.lock() {
                let entry = guard.entry(mac).or_insert_with(|| WinBleEntry {
                    mac,
                    ..Default::default()
                });
                if !local_name.is_empty() {
                    entry.name = local_name;
                }
                if rssi.is_some() {
                    entry.rssi = rssi;
                }
                if has_epd {
                    entry.has_epd_svc = true;
                }
            }

            if is_match {
                match_notify_rx.notify_waiters();
            }
            Ok(())
        });

        let stop_err_cb = stop_error.clone();
        let stop_notify_cb = stop_notify.clone();
        let stop_handler: TypedEventHandler<
            BluetoothLEAdvertisementWatcher,
            BluetoothLEAdvertisementWatcherStoppedEventArgs,
        > = TypedEventHandler::new(
            move |_sender, args: Ref<BluetoothLEAdvertisementWatcherStoppedEventArgs>| {
                if let Ok(args) = args.ok() {
                    if let Ok(err) = args.Error() {
                        if err != BluetoothError::Success {
                            if let Ok(mut g) = stop_err_cb.lock() {
                                *g = Some(err);
                            }
                            stop_notify_cb.notify_waiters();
                        }
                    }
                }
                Ok(())
            },
        );

        let rx_tok = watcher
            .Received(&rx_handler)
            .map_err(|e| format!("Không đăng ký được BLE Received handler: {e}"))?;
        let stop_tok = match watcher.Stopped(&stop_handler) {
            Ok(tok) => tok,
            Err(e) => {
                let _ = watcher.RemoveReceived(rx_tok);
                return Err(format!("Không đăng ký được BLE Stopped handler: {e}"));
            }
        };
        (rx_tok, stop_tok)
    };

    if let Err(e) = watcher.Start() {
        let _ = watcher.RemoveReceived(rx_tok);
        let _ = watcher.RemoveStopped(stop_tok);
        return Err(format!(
            "Không khởi động được BLE Watcher trên Windows: {e}. Kiểm tra quyền Bluetooth hoặc dùng 'Cầu nối Chrome/Edge (Web BLE)'."
        ));
    }

    let deadline = Instant::now() + timeout;
    let has_target = target.is_some() || target_mac.is_some();

    loop {
        if let Ok(g) = stop_error.lock() {
            if g.is_some() {
                break;
            }
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(rem) => break,
            _ = stop_notify.notified() => break,
            _ = match_notify.notified(), if has_target => {
                // Brief settle window so SCAN_RSP local_name arrives if first hit came from MAC/ADV_IND
                tokio::time::sleep(Duration::from_millis(450)).await;
                break;
            }
        }
    }

    let _ = watcher.Stop();
    let _ = watcher.RemoveReceived(rx_tok);
    let _ = watcher.RemoveStopped(stop_tok);

    let stopped_err = stop_error.lock().ok().and_then(|g| *g);
    Ok(stopped_err)
}

async fn probe_epd_service_by_mac(mac: u64) -> Option<String> {
    let op = BluetoothLEDevice::FromBluetoothAddressAsync(mac).ok()?;
    let dev = tokio::time::timeout(Duration::from_secs(4), op.into_future())
        .await
        .ok()?
        .ok()?;
    let dev_name = dev
        .Name()
        .ok()
        .map(|h| h.to_string().trim().to_string())
        .filter(|s| !s.is_empty());
    let epd_guid = uuid_to_guid(EPD_SERVICE_UUID);
    let svc_op = dev
        .GetGattServicesForUuidWithCacheModeAsync(epd_guid, BluetoothCacheMode::Uncached)
        .ok()?;
    let svc_res = tokio::time::timeout(Duration::from_secs(4), svc_op.into_future())
        .await
        .ok()?
        .ok()?;
    let ok = svc_res.Status() == Ok(GattCommunicationStatus::Success)
        && svc_res.Services().map(|s| s.Size().unwrap_or(0) > 0).unwrap_or(false);
    if let Ok(svcs) = svc_res.Services() {
        for s in svcs {
            let _ = s.Close();
        }
    }
    let _ = dev.Close();
    if ok {
        Some(dev_name.unwrap_or_else(|| format!("DIY-2_13C ({})", format_mac_u64(mac))))
    } else {
        None
    }
}

pub async fn scan_eink_devices_targeted(
    target_query: Option<&str>,
    include_all_ble: bool,
    timeout_secs: u64,
) -> Result<EinkScanResult, String> {
    let adapter_state = check_windows_bluetooth_ready().await?;
    let target = target_query.map(str::trim).filter(|s| !s.is_empty());
    let target_mac = target.and_then(parse_full_mac_u64);

    let entries: Arc<Mutex<HashMap<u64, WinBleEntry>>> = Arc::new(Mutex::new(HashMap::new()));
    enumerate_windows_ble_cache(&entries, target, include_all_ble).await;

    let scan_dur = Duration::from_secs(timeout_secs.clamp(5, 20));
    let stopped_err = run_winrt_advertisement_scan(
        scan_dur,
        if include_all_ble { None } else { target },
        if include_all_ble { None } else { target_mac },
        entries.clone(),
    )
    .await?;

    if let Some(mac) = target_mac {
        let already_seen = entries
            .lock()
            .map(|g| g.contains_key(&mac))
            .unwrap_or(false);
        if !already_seen {
            if let Some(probed_name) = probe_epd_service_by_mac(mac).await {
                if let Ok(mut guard) = entries.lock() {
                    guard.insert(
                        mac,
                        WinBleEntry {
                            mac,
                            name: probed_name,
                            rssi: None,
                            has_epd_svc: true,
                        },
                    );
                }
            }
        }
    }

    let snapshot: Vec<WinBleEntry> = entries
        .lock()
        .map(|g| g.values().cloned().collect())
        .unwrap_or_default();
    let total_ble_seen = snapshot.len();

    let mut devices = Vec::new();
    for entry in snapshot {
        let addr = format_mac_u64(entry.mac);
        let kind_opt = classify_eink_device_name(&entry.name);
        let matched_target = target
            .map(|q| {
                matches_target_query(
                    q,
                    &addr,
                    &addr,
                    (!entry.name.is_empty()).then_some(entry.name.as_str()),
                )
            })
            .unwrap_or(false);

        let should_include =
            matched_target || kind_opt.is_some() || entry.has_epd_svc || include_all_ble;
        if !should_include {
            continue;
        }

        let display_name = if !entry.name.is_empty() {
            entry.name.clone()
        } else if matched_target {
            if let Some(q) = target {
                format!("{q} ({addr})")
            } else {
                format!("EPD-{addr}")
            }
        } else if entry.has_epd_svc {
            format!("EPD-{addr}")
        } else {
            format!("BLE-{addr}")
        };

        let device_kind = if let Some(kind) = kind_opt {
            kind.to_string()
        } else if entry.has_epd_svc {
            "EPD BLE".to_string()
        } else if matched_target {
            "Khớp mã mục tiêu".to_string()
        } else {
            "BLE khác".to_string()
        };

        devices.push(EinkDeviceInfo {
            id: addr.clone(),
            name: display_name,
            rssi: entry.rssi,
            device_kind,
            address: addr,
            matched_target,
        });
    }

    devices.sort_by(|a, b| {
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

    if include_all_ble && devices.len() > 40 {
        devices.truncate(40);
    }

    let diagnostic = if let Some(bt_err) = stopped_err {
        if devices.is_empty() {
            format!(
                "{} Có thể bấm 'Cầu nối Chrome/Edge (Web BLE)' để kết nối ngay qua trình duyệt.",
                format_bt_error(bt_err)
            )
        } else {
            format_scan_diagnostic(&devices, total_ble_seen, target)
        }
    } else {
        format_scan_diagnostic(&devices, total_ble_seen, target)
    };

    Ok(EinkScanResult {
        adapter_state,
        total_ble_seen,
        devices,
        diagnostic,
    })
}

async fn resolve_target_mac_and_name(
    device_id: &str,
    device_name: &str,
) -> Result<(u64, String), String> {
    let label = if !device_name.trim().is_empty() {
        device_name.trim().to_string()
    } else {
        device_id.trim().to_string()
    };

    if let Some(mac) = parse_full_mac_u64(device_id).or_else(|| parse_full_mac_u64(device_name)) {
        // Brief active advertisement wait (same pattern as ajs-eink-sync) so DA14585 wakes/announces,
        // then proceed with direct FromBluetoothAddressAsync even if quiet.
        let entries = Arc::new(Mutex::new(HashMap::new()));
        let _ = run_winrt_advertisement_scan(
            Duration::from_secs(6),
            None,
            Some(mac),
            entries.clone(),
        )
        .await;
        let seen_name = entries
            .lock()
            .ok()
            .and_then(|g| g.get(&mac).map(|e| e.name.clone()))
            .filter(|s| !s.is_empty());
        return Ok((mac, seen_name.unwrap_or(label)));
    }

    let entries = Arc::new(Mutex::new(HashMap::new()));
    let target = if !device_name.trim().is_empty() {
        Some(device_name.trim())
    } else if !device_id.trim().is_empty() {
        Some(device_id.trim())
    } else {
        None
    };

    enumerate_windows_ble_cache(&entries, target, false).await;
    let find_in_entries = || -> Option<(u64, String)> {
        let guard = entries.lock().ok()?;
        for e in guard.values() {
            let addr = format_mac_u64(e.mac);
            let hit_id = !device_id.trim().is_empty()
                && matches_target_query(
                    device_id,
                    &addr,
                    &addr,
                    (!e.name.is_empty()).then_some(e.name.as_str()),
                );
            let hit_name = !device_name.trim().is_empty()
                && matches_target_query(
                    device_name,
                    &addr,
                    &addr,
                    (!e.name.is_empty()).then_some(e.name.as_str()),
                );
            if hit_id || hit_name {
                let name = if !e.name.is_empty() {
                    e.name.clone()
                } else {
                    label.clone()
                };
                return Some((e.mac, name));
            }
        }
        None
    };

    if let Some(hit) = find_in_entries() {
        return Ok(hit);
    }

    let _ = run_winrt_advertisement_scan(Duration::from_secs(14), target, None, entries.clone())
        .await?;

    if let Some(hit) = find_in_entries() {
        return Ok(hit);
    }

    let total_seen = entries.lock().map(|g| g.len()).unwrap_or(0);
    Err(format!(
        "Không tìm thấy thiết bị E-Ink '{label}' trên Windows (quét thấy {total_seen} thiết bị BLE). Hãy nhập thẳng MAC 12 ký tự (VD: 18BC5A7C2ABF) hoặc dùng 'Cầu nối Chrome/Edge (Web BLE)' để quét & tự lưu MAC về zSD."
    ))
}

struct WinGattHandle {
    device: BluetoothLEDevice,
    session: Option<GattSession>,
    service: GattDeviceService,
    chr: GattCharacteristic,
    ver_chr: Option<GattCharacteristic>,
}

impl WinGattHandle {
    fn close(self) {
        let _ = self.service.Close();
        if let Some(s) = self.session {
            let _ = s.Close();
        }
        let _ = self.device.Close();
    }
}

async fn open_epd_gatt(mac: u64, label: &str) -> Result<WinGattHandle, String> {
    let dev_op = BluetoothLEDevice::FromBluetoothAddressAsync(mac)
        .map_err(|e| format!("Không mở được BluetoothLEDevice cho {label}: {e}"))?;
    let device = tokio::time::timeout(Duration::from_secs(10), dev_op.into_future())
        .await
        .map_err(|_| format!("Timeout kết nối BLE tới {label}."))?
        .map_err(|e| format!("Không kết nối được với {label}: {e}"))?;

    let sess_op = device
        .BluetoothDeviceId()
        .ok()
        .and_then(|dev_id| GattSession::FromDeviceIdAsync(&dev_id).ok());
    let session = match sess_op {
        Some(op) => match tokio::time::timeout(Duration::from_secs(4), op.into_future()).await {
            Ok(Ok(s)) => {
                let _ = s.SetMaintainConnection(true);
                Some(s)
            }
            _ => None,
        },
        None => None,
    };

    let svc_op = device
        .GetGattServicesForUuidWithCacheModeAsync(
            uuid_to_guid(EPD_SERVICE_UUID),
            BluetoothCacheMode::Uncached,
        )
        .map_err(|e| format!("Không đọc được GATT Service EPD: {e}"))?;
    let svc_res = tokio::time::timeout(Duration::from_secs(10), svc_op.into_future())
        .await
        .map_err(|_| "Timeout khám phá dịch vụ GATT trên thiết bị E-Ink.".to_string())?
        .map_err(|e| format!("Lỗi khám phá GATT services: {e}"))?;

    let svc_status = svc_res
        .Status()
        .map_err(|e| format!("Lỗi trạng thái GATT service: {e}"))?;
    if svc_status != GattCommunicationStatus::Success {
        let _ = device.Close();
        return Err(format!(
            "Không mở được dịch vụ EPD trên {label} ({svc_status:?}). Kiểm tra màn còn pin & không bị chiếm bởi trình duyệt."
        ));
    }

    let service = {
        let services = svc_res
            .Services()
            .map_err(|e| format!("Lỗi đọc danh sách GATT services: {e}"))?;
        services.into_iter().next()
    }
    .ok_or_else(|| "Thiết bị không có EPD Service (62750001-...).".to_string())?;

    let chr_op = service
        .GetCharacteristicsForUuidWithCacheModeAsync(
            uuid_to_guid(EPD_CHAR_UUID),
            BluetoothCacheMode::Uncached,
        )
        .map_err(|e| format!("Không tìm được EPD Characteristic: {e}"))?;
    let chr_res = tokio::time::timeout(Duration::from_secs(8), chr_op.into_future())
        .await
        .map_err(|_| "Timeout đọc EPD Characteristic.".to_string())?
        .map_err(|e| format!("Lỗi đọc EPD Characteristic: {e}"))?;
    if chr_res.Status() != Ok(GattCommunicationStatus::Success) {
        let _ = service.Close();
        let _ = device.Close();
        return Err("Không đọc được EPD Characteristic (62750002-...).".to_string());
    }
    let chr = {
        chr_res
            .Characteristics()
            .ok()
            .and_then(|c| c.into_iter().next())
    }
    .ok_or_else(|| "Thiết bị không có EPD Characteristic (62750002-...).".to_string())?;

    let ver_chr = if let Ok(v_op) = service.GetCharacteristicsForUuidWithCacheModeAsync(
        uuid_to_guid(EPD_VER_UUID),
        BluetoothCacheMode::Uncached,
    ) {
        tokio::time::timeout(Duration::from_millis(1200), v_op.into_future())
            .await
            .ok()
            .and_then(|r| r.ok())
            .filter(|r| r.Status() == Ok(GattCommunicationStatus::Success))
            .and_then(|r| r.Characteristics().ok())
            .and_then(|c| c.into_iter().next())
    } else {
        None
    };

    Ok(WinGattHandle {
        device,
        session,
        service,
        chr,
        ver_chr,
    })
}

async fn write_win_gatt(
    chr: &GattCharacteristic,
    payload: &[u8],
    with_response: bool,
) -> Result<(), String> {
    let op = {
        let writer = DataWriter::new().map_err(|e| format!("DataWriter lỗi: {e}"))?;
        writer
            .WriteBytes(payload)
            .map_err(|e| format!("WriteBytes lỗi: {e}"))?;
        let buf = writer
            .DetachBuffer()
            .map_err(|e| format!("DetachBuffer lỗi: {e}"))?;
        let opt = if with_response {
            GattWriteOption::WriteWithResponse
        } else {
            GattWriteOption::WriteWithoutResponse
        };
        chr.WriteValueWithOptionAsync(&buf, opt)
            .map_err(|e| format!("Lỗi ghi BLE: {e}"))?
    };
    let status = tokio::time::timeout(Duration::from_secs(8), op.into_future())
        .await
        .map_err(|_| {
            format!(
                "Timeout ghi lệnh 0x{:02X} qua BLE",
                payload.first().copied().unwrap_or(0)
            )
        })?
        .map_err(|e| format!("Lỗi ghi BLE: {e}"))?;
    if status == GattCommunicationStatus::Success {
        Ok(())
    } else {
        Err(format!("GATT write thất bại: {status:?}"))
    }
}

async fn stream_plane_win(
    chr: &GattCharacteristic,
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

        let mut res = write_win_gatt(chr, &pkt, use_reply).await;
        if res.is_err() {
            tokio::time::sleep(Duration::from_millis(250)).await;
            res = write_win_gatt(chr, &pkt, true).await;
        }
        if res.is_err() {
            tokio::time::sleep(Duration::from_millis(500)).await;
            res = write_win_gatt(chr, &pkt, true).await;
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
    let _ = check_windows_bluetooth_ready().await?;
    let (mac, resolved_name) = resolve_target_mac_and_name(device_id, device_name).await?;
    let handle = open_epd_gatt(mac, &resolved_name).await?;

    let mut fw_str: Option<String> = None;
    if let Some(ref vchr) = handle.ver_chr {
        if let Ok(op) = vchr.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached) {
            if let Ok(Ok(res)) = tokio::time::timeout(Duration::from_millis(900), op.into_future()).await {
                if res.Status() == Ok(GattCommunicationStatus::Success) {
                    if let Ok(val) = res.Value() {
                        if let Ok(bytes) = buffer_to_vec(&val) {
                            if let Some(v0) = bytes.first() {
                                fw_str = Some(format!("0x{v0:02x}"));
                            }
                        }
                    }
                }
            }
        }
    }

    let notify_state = Arc::new(NotifyState::new());
    let notify_token = {
        let st_cb = notify_state.clone();
        let val_handler: TypedEventHandler<GattCharacteristic, GattValueChangedEventArgs> =
            TypedEventHandler::new(move |_chr, args: Ref<GattValueChangedEventArgs>| {
                if let Ok(args) = args.ok() {
                    if let Ok(val) = args.CharacteristicValue() {
                        if let Ok(bytes) = buffer_to_vec(&val) {
                            st_cb.ingest_bytes(&bytes);
                        }
                    }
                }
                Ok(())
            });
        handle.chr.ValueChanged(&val_handler).ok()
    };
    if let Ok(cccd_op) = handle.chr.WriteClientCharacteristicConfigurationDescriptorAsync(
        GattClientCharacteristicConfigurationDescriptorValue::Notify,
    ) {
        let _ = tokio::time::timeout(Duration::from_secs(3), cccd_op.into_future()).await;
    }
    tokio::time::sleep(Duration::from_millis(120)).await;

    let result: Result<EinkPushReceipt, String> = async {
        write_win_gatt(&handle.chr, &[CMD_INIT], true).await?;

        let wait_mtu_deadline = Instant::now() + Duration::from_millis(2000);
        while notify_state.mtu.load(Ordering::SeqCst) == 0 && Instant::now() < wait_mtu_deadline {
            let rem = wait_mtu_deadline.saturating_duration_since(Instant::now());
            let _ = tokio::time::timeout(rem, notify_state.mtu_notify.notified()).await;
        }

        let raw_mtu = notify_state.mtu.load(Ordering::SeqCst);
        let effective_mtu = if raw_mtu > 0 {
            raw_mtu
        } else if let Some(ref s) = handle.session {
            s.MaxPduSize()
                .ok()
                .map(|p| p.saturating_sub(3))
                .filter(|&m| m >= 20)
                .unwrap_or(20)
        } else {
            20
        };
        let chunk_size = (effective_mtu.saturating_sub(2) as usize).clamp(18, 240);

        if use_flash_slot {
            notify_state.img_rdy.store(0, Ordering::SeqCst);
            write_win_gatt(&handle.chr, &[CMD_IMG_SLOT, 0x01, 0x00], true).await?;
            let rdy_deadline = Instant::now() + Duration::from_millis(8000);
            while notify_state.img_rdy.load(Ordering::SeqCst) == 0 && Instant::now() < rdy_deadline
            {
                let rem = rdy_deadline.saturating_duration_since(Instant::now());
                let _ = tokio::time::timeout(rem, notify_state.img_notify.notified()).await;
            }
            if notify_state.img_rdy.load(Ordering::SeqCst) != 1 {
                return Err("Thiết bị không phản hồi `img=rdy` sau khi mở khe flash.".to_string());
            }
        }

        stream_plane_win(&handle.chr, bw_plane, true, chunk_size).await?;
        stream_plane_win(&handle.chr, red_plane, false, chunk_size).await?;

        if use_flash_slot {
            write_win_gatt(&handle.chr, &[CMD_IMG_SLOT, 0x02], true).await?;
        }

        write_win_gatt(&handle.chr, &[CMD_REFRESH], true).await?;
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

    if let Some(tok) = notify_token {
        let _ = handle.chr.RemoveValueChanged(tok);
    }
    if let Ok(unsub_op) = handle.chr.WriteClientCharacteristicConfigurationDescriptorAsync(
        GattClientCharacteristicConfigurationDescriptorValue::None,
    ) {
        let _ = tokio::time::timeout(Duration::from_millis(800), unsub_op.into_future()).await;
    }
    handle.close();

    result
}

pub async fn sync_clock_mode_eink(
    device_id: &str,
    device_name: &str,
    mode: u8,
) -> Result<String, String> {
    let _ = check_windows_bluetooth_ready().await?;
    let (mac, resolved_name) = resolve_target_mac_and_name(device_id, device_name).await?;
    let handle = open_epd_gatt(mac, &resolved_name).await?;

    let tz_hours = (Local::now().offset().local_minus_utc() / 3600) as i8;
    let args = build_set_time_payload(Utc::now().timestamp(), tz_hours, mode);
    let mut payload = Vec::with_capacity(1 + args.len());
    payload.push(CMD_SET_TIME);
    payload.extend_from_slice(&args);

    let res = write_win_gatt(&handle.chr, &payload, true).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    handle.close();
    res?;

    Ok(format!(
        "Đã đồng bộ giờ & đưa {resolved_name} về chế độ gốc (Mode {mode})."
    ))
}
