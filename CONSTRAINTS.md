# PROJECT CONSTRAINTS & QUALITY GATES — zSD (`zsd`)

- **App Slug:** `zsd`
- **Stack:** `tauri-rust-ts`
- **UI Archetype:** `custom`
- **Security Tier:** `s1`
- **Shared zApp Infra Modules:** `ota`

## 1. Kiến trúc & Biên giới an toàn
1. **Frontend (`src/`):** TypeScript + Vite thuần (không React/Electron), style tập trung ở `tokens.css` và `src/styles/app.css` với 6 tone màu OKLCH (`technical`, `austere`, `utilitarian`, `luxury`, `eink`, `analytics`).
2. **Backend (`src-tauri/src/`):** Tauri v2 + Rust 2021; quản lý multi-account vault mã hóa AES-256-GCM, quét telemetry read-only, điều phối ORCA CLI, OTA GitHub Releases, BLE E-Ink & Web BLE Bridge, TLS CA merger.
3. **Policy-Safe:** Mọi luồng sync quota chỉ qua `agy -p /usage --output-format json` và `agy acp --login`; không tự xoay tài khoản khi gặp 429 hoặc chưa mở quyền.
4. **StatusLine mặc định:** Giữ `orcaStatuslineEnabled: false` theo mặc định để không ghi đè footer model/tips chuẩn của `agy` CLI trừ khi người dùng chủ động bật.

## 2. Cổng Chất lượng Mức 1 (Trước khi Commit)
- `npm run build` (`tsc && vite build`) phải pass với 0 lỗi TypeScript.
- `cargo test --manifest-path src-tauri/Cargo.toml` phải pass toàn bộ unit tests với 0 lỗi biên dịch và 0 cảnh báo ở các module được chạm tới.
- Không chứa secret, token, email cá nhân, hoặc đường dẫn ổ đĩa local (`/Volumes/`, `C:\Users\`) trong mã nguồn và tài liệu Markdown.

## 3. Cổng Chất lượng Mức 2 (Phát hành OTA Release)
- Đồng bộ cùng một số phiên bản mới (`latest > current`) trên cả 5 tệp: `package.json`, `package-lock.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/tauri.conf.json`.
- Chạy `bash scripts/sync_to_brain.sh` đồng bộ bài học & snapshot về `$HOME/.zapp-brain`.
- Push nhánh `main` và tag `vX.Y.Z` để workflow `.github/workflows/build.yml` build đủ `.dmg` (macOS) + `.exe`/`.msi` (Windows) và phát hành GitHub Release.
