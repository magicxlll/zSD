# Kiến trúc & Case Tham Chiếu — zSD (`zsd`)

> Các mục `### Case:` được `zapp-brain harvest` đồng bộ sang `$HOME/.zapp-brain/05-Apps-Knowledge/zsd/zsd-CASES.md`.

### Case: Model-Aware Context Window & /compact vs New-Session Decision Engine
- **Vấn đề:** Mỗi họ model có cửa sổ ngữ cảnh và điểm nghẽn hiệu quả/auto-compact khác nhau (Gemini 1M tự nén quanh ~500K, Claude 200K tự nén quanh ~170K, GPT/DeepSeek 128K–256K), trong khi đếm step thô không phản ánh đúng lúc nào nên `/compact` và lúc nào nên đổi phiên mới.
- **Giải pháp (`src-tauri/src/session_analytics.rs`, `src-tauri/src/telemetry.rs`, `src/main.ts`):**
  1. `ModelContextProfile` tách riêng `context_window`, `compact_at`, `new_session_at` và `auto_compact_at` theo model/source.
  2. `detect_compactions` phát hiện đồng thời marker tường minh (`CHECKPOINT`, `compact_boundary`, `isCompactSummary`, `summary`) và sụt giảm ngữ cảnh bền vững (>=30K và <=62%), bỏ qua nhiễu 1 bước phụ.
  3. Ma trận quyết định 4 trạng thái (`wait`, `continue`, `compact`, `new_session`) dựa trên vùng ngữ cảnh, số lần nén (`>= 2–3` lần nén nên mở phiên mới thay vì nén tiếp), sự cố sập cache và dự báo số bước còn lại tới ngưỡng.
  4. UI cung cấp sparkline 24 điểm trong danh sách phiên, thanh cảnh báo chủ động kèm nút 1 chạm (`/compact` thẳng tới tab ORCA hoặc copy prompt bàn giao), và biểu đồ toàn phiên 140 điểm tương tác trong modal Analytics.

### Case: DIY-2_13C BLE E-Ink Direct Sync & Web BLE Bridge
- **Vấn đề:** Đồng bộ trực tiếp thông số quota/usage và lịch âm Việt Nam lên màn hình E-Ink `DIY-2_13C` trên cả macOS (`btleplug`) và Windows (`windows-rs` GATT) khi một số máy Windows/macOS gặp giới hạn quyền quét BLE nền.
- **Giải pháp (`src-tauri/src/eink_ble.rs`, `eink_ble_win.rs`, `eink_bridge.rs`, `eink_renderer.rs`):**
  - Kết xuất ảnh 1-bit + kênh đỏ chuẩn `252x120` / `120x252`, truyền trực tiếp qua GATT hoặc mở localhost Web BLE Bridge (`127.0.0.1:0` + token bảo vệ) để trình duyệt Chromium đẩy khung hình và ghi nhận lại địa chỉ MAC về zSD.

### Case: Policy-Safe Multi-Account AES-256-GCM Vault & ORCA Control Plane
- **Giải pháp (`src-tauri/src/credentials.rs`, `agy_cli.rs`, `orca.rs`, `lib.rs`):**
  - Lưu trữ nhiều tài khoản trong `vault.enc` (AES-256-GCM, key `0600`), đồng bộ credential qua OS Keychain / Windows Credential Manager, khóa background sync tài khoản phụ khi bật Policy-Safe, và tích hợp trực tiếp lệnh ORCA (`agent list`, `terminal send`, smart handoff, `/resume`).
