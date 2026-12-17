# AGENT DIRECTIVES FOR zSD (`zsd`)

> Thuộc hệ sinh thái **zApp** · Stack: `tauri-rust-ts` · UI: `custom` · Bảo mật: `s1` · Hạ tầng: `ota`  
> Kho tri thức trung tâm: `$HOME/.zapp-brain` (`INDEX_MOC.md`)

## 1. GIAO THỨC MỞ PHIÊN (`"đọc memory dự án..."`) & DRIFT GUARD (BẮT BUỘC)
> **`PROJECT_MEMORY.md` là bộ não làm việc quan trọng nhất của dự án.**
1. Khi người dùng mở phiên bằng **`"đọc memory dự án..."`** / **`"đọc bộ nhớ dự án..."`**:
   - Chạy Drift Guard (`git branch --show-current`, `git status --short`, `git rev-list --left-right --count origin/<branch>...HEAD`, `git worktree list`) — cảnh báo ngay nếu lệch `origin` hoặc có thay đổi chưa commit.
   - Đọc **trọn vẹn 100% `PROJECT_MEMORY.md`** (`<= 32 KB / 320 dòng`), đối chiếu `CONSTRAINTS.md` nếu cần.
   - Chỉ tra `zapp-brain query "<chủ đề>" --budget 1500` khi cần quy chuẩn hệ sinh thái rồi triển khai ngay yêu cầu.

## 2. TRUY VẤN TRI THỨC TIẾT KIỆM TOKEN (`zapp-brain`)
- **KHÔNG** đọc tràn lan tài liệu trong `$HOME/.zapp-brain`. Cần chuẩn/bài học gì hãy chạy:
  ```sh
  zapp-brain query "<từ khóa>" --budget 1500
  ```
- Đọc tối đa 1–2 ghi chú nguyên tử liên quan trực tiếp qua `zapp-brain read <slug>` khi cần thêm chi tiết.

## 3. KIẾN TRÚC BỘ NHỚ 3 TẦNG (ZERO-TRUNCATION)
- **Tầng 0 (`AGENTS.md`)**: Tệp này (`<= 18 KB / 200 dòng`).
- **Tầng 1 (`PROJECT_MEMORY.md`)**: `<= 32 KB / 320 dòng`, giữ tối đa **5 `BƯỚC`** gần nhất & **15 bài học nóng**; đẩy chi tiết RCA/ADR dài sang Tầng 2 (`docs/LESSONS_LEARNED.md`, `docs/ARCHITECTURE_DECISIONS.md`).
- **Cảnh báo Ngữ cảnh Phiên:** Chạm vùng nên `/compact` (ví dụ Gemini `>= 150K`, Claude `>= 110K`) nhắc chạy `/compact`; chạm vùng quá tải hoặc mất cache lặp lại nhắc chốt Memory + `bash scripts/sync_to_brain.sh` + `git push` rồi mở phiên mới với `"đọc memory dự án và tiếp tục ..."`.

## 4. BẢO MẬT, CHÍNH SÁCH GOOGLE & CHỐNG RÒ RỈ (`s1`)
- **Vault AES-256-GCM:** Lưu cục bộ tại thư mục App Data (`vault.enc` + `vault.key` quyền `0600`), đồng bộ OS Keychain / Credential Manager. **Cấm** commit secret, token, email cá nhân, hoặc đường dẫn ổ đĩa máy dev vào Git hay Markdown.
- **Policy-Safe Guardrails:** Không trích xuất OAuth client secret từ binary, không gọi private internal endpoint; chỉ dùng `agy -p /usage --output-format json` (`0` turns, `0` tokens) và `agy acp --login`.
- **SQLite / Transcript Read-Only:** Chỉ mở DB bằng `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON`, tuyệt đối không giữ khóa ghi của `agy` / ORCA.
- **UI/UX Law:** Tuân thủ bảng token OKLCH tại `tokens.css` (6 tone gồm `eink` & `analytics`), không emoji làm icon điều hướng, số liệu dùng `tabular-nums`, tiếng Việt chuẩn.

## 5. KỶ LUẬT SKILLS, GIT PUSH & TỰ ĐỘNG HỌC NGƯỢC (AUTO-LEARNING)
- Kiểm tra chất lượng trước khi commit/release theo `CONSTRAINTS.md`:
  ```sh
  npm run build
  cargo test --manifest-path src-tauri/Cargo.toml
  ```
- **Sau MỖI lần debug xong, thêm tính năng hoặc `"Kết thúc phiên"` (BẮT BUỘC):**
  1. Ghi RCA + quy tắc phòng tái phát vào `docs/LESSONS_LEARNED.md` (gắn `[GLOBAL:security|uiux|audio|git|standard]` cho bài học dùng chung toàn hệ sinh thái, hoặc chạy `zapp-brain learn --promote-global ...`; bỏ tag nếu chỉ riêng `zsd`) và cập nhật tóm tắt vào `PROJECT_MEMORY.md`.
  2. Nếu có kiến trúc/pattern đáng làm mẫu tham chiếu, ghi vào `docs/ARCHITECTURE_DECISIONS.md` dưới tiêu đề `### Case: <Tên case>`.
  3. Chạy `bash scripts/sync_to_brain.sh` để thu hoạch sang `05-Apps-Knowledge/zsd/` và đồng bộ `[GLOBAL]` về `$HOME/.zapp-brain`.
- Kết thúc phiên sửa code phải `git commit` + `git push origin <branch>` và báo rõ 2 dòng trạng thái:
  `Git Sync: branch=<nhánh> | HEAD=<sha> | origin=<đã đồng bộ / lệch +N> | dirty=<0 / N file>`
  `Brain Sync: app=zsd | harvested=<+N lessons, +M cases, +G global> | brain_HEAD=<sha>`
