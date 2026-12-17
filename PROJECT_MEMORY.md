# PROJECT MEMORY: zSD

- **Ứng dụng**: `zSD` (`zsd`) · Stack: `tauri-rust-ts` · UI: `custom` (6 tone OKLCH + `tokens.css`) · Security: `s1` · Infra: `ota`
- **Phiên bản**: `v0.2.5`
- **Kho não chung**: `$HOME/.zapp-brain/05-Apps-Knowledge/zsd/`
- **Git**: nhánh `main` · Release tự động qua `.github/workflows/build.yml` khi push tag `v*`

## Quy tắc cốt lõi đang hiệu lực
1. **Policy-Safe:** Chỉ dùng `agy -p /usage --output-format json` và `agy acp --login`; khóa background sync acc phụ khi bật Policy-Safe.
2. **Read-Only Telemetry:** Quét `conversation_summaries.db` bằng `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` và đọc transcript JSONL không ghi file.
3. **ORCA & `agy` CLI StatusLine:** Mặc định để `agy` CLI hiển thị dòng model/tips gốc (chỉ ghi `"statusLine"` vào `agy` `settings.json` khi bật tùy chọn trong Cài đặt, tuyệt đối giữ nguyên khóa `"title"` hook của ORCA).
4. **Zero-PII:** Không lưu đường dẫn `/Volumes/`, email thật hay token trong repo hoặc docs.

## 5 BƯỚC gần nhất
- **BƯỚC 5 (v0.2.5 · 2026-12-17):** Khôi phục footer mặc định `agy` CLI (gỡ `statusLine` override + cập nhật nhận diện `preview_looks_like_agy`), tích hợp biểu đồ Context Window từng phiên (sparkline + trajectory 140 điểm + gauge zone + phát hiện `CHECKPOINT`/compaction + bộ gợi ý `/compact` vs `Đổi phiên mới` + cảnh báo chủ động & tooltip tray), đồng bộ nâng cấp BLE/TLS v0.2.4, kết nối `zapp-brain`, nâng bản `v0.2.5` phát hành OTA.
- **BƯỚC 4 (v0.2.4 WIP):** Hỗ trợ BLE E-Ink đa nền tảng macOS (`btleplug`) & Windows (`windows-rs` + `eink_ble_win.rs`), Web BLE Bridge (`eink_bridge.rs`), nạp bộ Root CA + proxy TLS doanh nghiệp (`tls_certs.rs`).
- **BƯỚC 3 (v0.2.3):** Sửa quét BLE có mục tiêu (`DIY-2_13C`), fallback hậu tố MAC & chẩn đoán adapter.
- **BƯỚC 2 (v0.2.2):** Đồng bộ trực tiếp màn hình E-Ink `DIY-2_13C` bố cục lịch âm Việt Nam dọc + usage AI.
- **BƯỚC 1 (v0.2.0–v0.2.1):** Giao diện Session Analytics 6 màu, Optimum Score, biểu đồ chi phí/ngữ cảnh theo bước và Policy-Safe guardrails.

## Bài học nóng (<= 15)
1. **`agy` CLI footer bị ghi đè bởi `statusLine`:** `statusline.rs` ghi `"statusLine"` vào `$HOME/.gemini/antigravity-cli/settings.json`; khi tắt cần giữ nguyên khóa `"title"` của ORCA và vẫn nhận diện preview mặc định của `agy` (`Auto mode:`, `shift+tab to cycle`).
2. **`CHECKPOINT` của AGY nằm trước bước giảm ngữ cảnh 1 nhịp:** Bản ghi `CHECKPOINT` tự mang tổng token trước nén (ví dụ ~518K); bước `PLANNER_RESPONSE` ngay sau nó mới sụt về ~45K kèm `cache_read_tokens = 0`. Phải lấy `current_context` ở bước cuối thực tế (không `max` với bước liền trước) và không phạt nhầm mất cache tại bước vừa nén.
3. **OTA so sánh `latest > current` chặt theo semver (`[GLOBAL:git]`):** Nếu bản cài test trên máy đã mang version WIP (như `0.2.4`), release tag phải nhảy lên `v0.2.5` trên cả 5 tệp (`package.json`, `package-lock.json`, `Cargo.toml`, `Cargo.lock`, `tauri.conf.json`) thì máy test mới nhận OTA.
4. **Telemetry proxy HTTPS & Web BLE:** Dùng `webpki-root-certs` + `rustls-native-certs` + custom PEM/DER (`tls_certs.rs`) cho `agy /usage` qua proxy công ty; dùng localhost Web BLE Bridge (`127.0.0.1:0` + token) làm cầu nối trình duyệt cho thiết bị BLE khó quét trực tiếp.
5. **Module Windows-only `tokio::select!`:** `eink_ble_win.rs` (`#[cfg(target_os = "windows")]`) yêu cầu feature `"macros"` của `tokio` trong `Cargo.toml`; lỗi này ẩn trên macOS nên cần kiểm tra log CI `windows-latest` khi release.
