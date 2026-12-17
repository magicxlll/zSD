# Gemini / Antigravity Context — zSD

- Read `AGENTS.md` and `PROJECT_MEMORY.md` first (the project's working memory).
- On `"đọc memory dự án..."` (or `"đọc bộ nhớ dự án..."`), run Git Drift Guard, read 100% of `PROJECT_MEMORY.md`, and execute the request right away.
- Query shared ecosystem standards/lessons cleanly via `zapp-brain query "<topic>" --budget 1500` instead of reading raw files across `$HOME/.zapp-brain`.
- Never write `/Volumes/`, `C:\Users\`, emails, or secrets into repo code or Markdown docs.
- After every bug fix, feature completion, or session end: update `docs/LESSONS_LEARNED.md` (tag `[GLOBAL:<cat>]` or use `zapp-brain learn --promote-global` for shared lessons), `docs/ARCHITECTURE_DECISIONS.md` (`### Case: ...`), `PROJECT_MEMORY.md`, and run `bash scripts/sync_to_brain.sh` before `git commit && git push`.
