<div align="center">

# zSD

**Lightweight multi-account quota, token telemetry & session step-health monitor for Google Antigravity CLI (`agy`), Claude Code, and ORCA.**

[![Build zSD (.exe / .dmg)](https://github.com/magicxlll/zSD/actions/workflows/build.yml/badge.svg)](https://github.com/magicxlll/zSD/actions/workflows/build.yml)
[![Latest Release](https://img.shields.io/github/v/release/magicxlll/zSD?display_name=tag)](https://github.com/magicxlll/zSD/releases/latest)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Windows-1f2937)](#c%C3%A0i-%C4%91%E1%BA%B7t-nhanh)
[![Built with Tauri v2](https://img.shields.io/badge/Tauri-v2-24c8db?logo=tauri&logoColor=white)](https://tauri.app/)

</div>

---

**zSD** là ứng dụng Menu Bar / System Tray và desktop widget nhỏ gọn (~5.2 MB bundle, không dùng Electron) giúp theo dõi **nhiều tài khoản Google Antigravity (`agy`)** cùng lúc, giám sát **token tiêu thụ cục bộ theo thời gian thực** cho cả **Antigravity CLI** và **Claude Code**, đồng thời tích hợp trực tiếp vào thanh trạng thái **ORCA**.

## Tính năng chính

- **1-Click Tray & Ghim Always-on-Top (`Pin` + `Compact`):**
  - Đóng ở khay hệ thống (macOS Menu Bar / Windows System Tray), bấm 1 lần để mở ngay widget hoặc ghim nổi cố định trên cửa sổ code/ORCA.
- **Đa tài khoản Google Auth & Vault mã hóa AES-256-GCM:**
  - Thiết lập 1 lần đầu qua **Capture current agy login** hoặc đăng nhập thêm qua lệnh chính thức `agy acp --login`.
  - Lưu trữ cục bộ bằng **AES-256-GCM** (`vault.enc` + `vault.key` quyền `0600`), hỗ trợ chuyển nhanh tài khoản đang hoạt động (`keychain` trên macOS / Windows Credential Manager + token file).
  - **Mỗi tài khoản một màu nhận dạng riêng** (8 màu OKLCH có thể tuỳ chỉnh) và **kéo thả (`⋮⋮`) đổi vị trí** trực tiếp.
- **Phân biệt màu từng loại Quota & Ước lượng dung lượng động:**
  - Tách màu riêng cho từng pool & cửa sổ (`Gemini 5H`, `Gemini 7D`, `Claude / 3P 5H`, `Claude / 3P 7D`).
  - Hiển thị `%` còn lại, bộ đếm ngược tới lúc reset, lượng token cục bộ đã dùng trong cửa sổ `5h` / `7d`, và mức ước lượng động `~Còn / ~Tổng` *(do API `agy /usage` chỉ trả `%` còn lại và không công bố trần token cứng)*.
- **Theo dõi Model & Token thời gian thực (Antigravity CLI + Claude Code):**
  - Quét không khoá ghi (`SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON`) từ `~/.gemini/antigravity-cli` và `~/.claude/projects/*/*.jsonl`.
  - Tự động resolve model thực tế của Claude Code (ví dụ `claude-opus-5-5`, `claude-sonnet-5-5`, `claude-haiku-4-5`) kể cả khi cấu hình alias (`opus` / `sonnet` / `haiku`).
- **Đèn hiệu cảnh báo Step mỗi phiên (Session Health Beacon):**
  - Đèn **Xanh** (`< 65%` ngưỡng): tối ưu context.
  - Đèn **Vàng** (`65%–99%`): sắp đầy context — nên `/compact`.
  - Đèn **Đỏ nhấp nháy** (`>= 100%`): quá tải tối ưu — nên mở phiên mới.
  - Có thể tuỳ chỉnh ngưỡng (`600` / `800` / `1.200` / `1.600` steps) trong **Cài đặt**.
- **Tích hợp ORCA Terminal `statusLine`:**
  - Bật 1 chạm trong Cài đặt để ghi script `zsd-statusline.mjs` vào `~/.gemini/antigravity-cli/settings.json`, hiển thị ngay tài khoản + `%` quota dưới terminal ORCA.
- **4 Dark Tone & Tuỳ chỉnh Font Scale:**
  - Chọn giữa **Technical**, **Austere**, **Utilitarian**, **Luxury** cùng thanh chỉnh cỡ chữ `90%` – `145%`.

## Tuân thủ chính sách & Bảo mật

- **Không trích xuất OAuth client secret** từ binary.
- **Không gọi trực tiếp các private internal endpoint** (`daily-cloudcode-pa`, v.v.).
- Chỉ dùng giao diện CLI chính thức `agy -p /usage --output-format json` (`0` turns, `0` tokens) và `agy acp --login`.
- Tự động giãn cách đồng bộ tài khoản nền (`10`–`60` phút) để tránh tạo burst request.

## Cài đặt nhanh

Tải bản dựng sẵn cho nền tảng của bạn tại trang [GitHub Releases](https://github.com/magicxlll/zSD/releases):

| Hệ điều hành | Gói tải về | Ghi chú |
| :--- | :--- | :--- |
| **Windows (x64)** | `zSD_<version>_x64-setup.exe` / `.msi` | Bộ cài NSIS `.exe` hoặc `.msi` |
| **macOS (Apple Silicon)** | `zSD_<version>_aarch64.dmg` | Kéo `zSD.app` vào `/Applications` |

### Yêu cầu môi trường runtime
- Đã cài đặt [`agy` CLI](https://antigravity.google/) và nằm trong `PATH` (hoặc `~/.local/bin/agy`, `%LOCALAPPDATA%\Programs\agy\agy.exe`).
- Node.js (nếu bật tính năng ORCA Terminal `statusLine`).

## Tự build từ mã nguồn

### Yêu cầu
- **Node.js** `>= 20`
- **Rust** stable toolchain (`rustup`)
- Trên **Windows**: Microsoft C++ Build Tools + WebView2 Runtime (có sẵn trên Windows 10/11)

### Chạy phát triển & kiểm thử
```bash
npm install
npm run build
cargo test --manifest-path src-tauri/Cargo.toml
npm run tauri:dev
```

### Đóng gói Release cục bộ
```bash
npm run tauri:build
```

## Cấu trúc dự án

```text
├── .github/workflows/build.yml   # GitHub Actions CI: build Windows (.exe/.msi) & macOS (.dmg) + Release
├── tokens.css                    # OKLCH design tokens (4 dark tones, 8 account colors, quota colors)
├── src/
│   ├── main.ts                   # UI state, drag-drop reorder, quota/tokens/settings panels
│   ├── types.ts                  # TypeScript IPC & telemetry types
│   └── styles/app.css            # Workbench layout & accessible states
└── src-tauri/
    ├── tauri.conf.json           # Tauri v2 bundle & window config
    └── src/
        ├── agy_cli.rs            # Official `agy /usage` & `agy acp --login` integration
        ├── credentials.rs        # AES-256-GCM multi-account vault & OS Keychain/CredMan sync
        ├── telemetry.rs          # Read-only AGY CLI & Claude Code JSONL/SQLite telemetry scanner
        ├── statusline.rs         # ORCA terminal statusLine cache & hook writer
        ├── models.rs             # Shared Serde structs
        └── lib.rs                # Tauri commands, system tray & filesystem watcher
```
