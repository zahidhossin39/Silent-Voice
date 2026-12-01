# Silent Voice — Agent Summary

Free, local-first voice-to-text app for Windows. Hold hotkey → speak → release →
transcribed (optionally AI-processed) text pastes at the cursor. Tauri v2
(Rust backend + React 19/TS/Tailwind frontend), whisper.cpp sidecar for STT,
bundled llama.cpp for local LLM, Piper + sherpa-onnx for TTS.

**Deep reference:** `docs/HANDBOOK.md` holds the full architecture, subsystem
histories, and the WHY behind every rule below. Decisions that are hard to
reverse are recorded in `docs/adr/` (0001 system-audio capture per OS, 0002
the pinned, checked sherpa-onnx version, 0003 the MCP server over stdio): read them before changing those areas. **Read the matching handbook
section before touching:** overlay/pill, hotkey pipeline, inline proofreading
(squiggles/UIA), TTS engines, model catalogs, the updater, or release steps.

## Layout

- `src/` — React frontend. `components/dashboard/` (sidebar pages), `components/overlay/`
  (pill window), `stores/` (Zustand), `services/tauriBridge.ts` (all invokes,
  browser-safe), `services/catalog.ts` (model catalogs).
- `src-tauri/src/` — Rust. `lib.rs` (all commands + AppState), `system/`
  (hotkey, overlay, paste, tts, sherpa FFI, inline_check, squiggle, textfmt),
  `audio/`, `transcription/whisper.rs`, `llm/`, `models/`, `proofread.rs`.
- `src-tauri/sidecars/` — whisper (Vulkan build), `llama/`, `piper/`, `sherpa/`.

## Run / Build

```powershell
npm run dev                    # frontend only, browser, mock data
$env:PATH += ";$env:USERPROFILE\.cargo\bin"   # cargo NOT on system PATH
npm run tauri:dev              # full dev app
npx tauri build                # NSIS installer → Install/
.\scripts\rust-tests.ps1 [filter]  # Rust unit tests (plain cargo test dies: needs a comctl32 v6 manifest)
.\scripts\mutate.ps1 -File f -Find a -Replace b -Test t  # prove a test fails on the bug; always restores f
.\scripts\wait-dev-app.ps1         # wait until tauri:dev restarted after your last Rust edit
```

After `cargo build`, whisper DLLs must be copied from `sidecars/` into
`target/debug/` (and `sidecars/llama/` → `target/debug/llama/`) — not automatic.

## Hard rules (never change — full rationale in HANDBOOK §8, §16)

1. Overlay window stays **opaque**: no `.transparent(true)`, no
   `additional_browser_args`. Transparent always-on-top WebView2 goes invisible
   on this hardware.
2. Overlay `shadow(false)` stays off (shadow inflated outer_size → pill drift).
   Fixed 68×22 size; state transitions are CSS inside the window, never window
   resize tweens.
3. whisper.cpp boolean flags take no value (`--no-timestamps`, never
   `--no-timestamps false`).
4. Mode source `"local"` = bundled llama-server, NOT Ollama.
5. reqwest keeps the `"json"` feature.
6. `tauri.conf.json` `bundle.resources` stays in object-map form (array form
   broke installed builds).
7. STT catalog invariant: every `STT_MODELS` entry has `file === "ggml-<id>.bin"`
   and a curl-verified URL (HANDBOOK §15).
8. Sherpa TTS synthesis goes through the C-API FFI (`system/sherpa.rs`), never
   the CLI exe (ANSI codepage garbles non-Latin text). Pre-load
   `sherpa/onnxruntime.dll` by absolute path first.
9. Inline proofread: keep the editability gate, the CRLF `range_for()`
   verification, and the layered-window popup rendering (no WM_PAINT regions).
   Squiggle overlays are tiny Win32 layered windows, never a webview.
10. Tray record toggle bypasses the hotkey tap state machine — don't route it
    through on_pressed/on_released.
11. Main window close = hide (tray owns quit); single-instance plugin stays
    registered first.

## Key facts

- Data root `%APPDATA%\SilentVoice\` (models, llm, tts, history.json, logs).
  Settings live in `settings.json` via `tauri-plugin-store` (localStorage is only
  the browser-dev fallback; the key is `silent-voice-settings` in both).
- Pipeline: hotkey release → trim_silence gate → whisper sidecar →
  collapse_repeated_words → optional LLM → replacements → format_numbers →
  paste. Any AI failure falls back to raw text — user never loses words.
- Accent color orange `#f97316`. Icon source `app-icon.svg`
  (`npx tauri icon app-icon.svg` regenerates).
- Updater is non-silent: sidebar "Update available" button installs on click;
  Settings' manual check installs immediately.
- Release: bump version in `package.json` + `tauri.conf.json` + `Cargo.toml`,
  commit, `git tag vX.Y.Z`, push tag → CI builds draft release → set label
  "Latest" (not "None" or pre-release: the updater follows the Latest flag) → publish. Details in HANDBOOK §16.
- Phase 5 (always-listening VAD/wake-word) was dropped by the user — do not build it.
- macOS and Linux build, install, launch, and transcribe — gated by
  `cross-platform-build.yml` (boot + whisper smoke test + signing check).
  Untested there: hotkey/paste, TTS, per-app profiles, the updater. Inline
  proofreading now exists on all three: UIA on Windows, Accessibility on macOS,
  AT-SPI on Linux (`inline_unix.rs` over `ax.rs` / `atspi.rs`). See `PORTING.md`.
- Notetaker "Record only" + local MCP server: `silent-voice --mcp` (stdio, `src-tauri/src/mcp.rs`,
  rmcp 3.11) lets an AI agent list meetings, fetch audio as WAV piece files, and save
  transcripts/summaries (undoable). HANDBOOK §18, ADR 0003. Nothing but protocol on stdout.
- Notetaker Others (computer sound): WASAPI loopback / ScreenCaptureKit (macOS 13+) /
  PulseAudio monitor, behind `audio/system_audio.rs` (ADR 0001, HANDBOOK §17).
  macOS minimum is 12. sherpa-onnx is pinned by `sidecars/sherpa/VERSION` and
  checked at load + by layout tests (ADR 0002).
- Wayland (Hyprland/Sway only): compositor keybind runs `silent-voice --start/--stop`
  (forwarded via single-instance), paste via `wtype`. AUR `silent-voice-bin` is
  published by `aur.yml` on release; it drops `.package-managed` so the in-app updater stays off.

**Current state:** v0.3.0 (Notetaker "Record only" toggle + local MCP server so an AI agent transcribes meetings; window sized to the screen; Notetaker/Home/Model Store redesign for small screens with info icons; accuracy shown as accuracy). v0.2.0 tagged (Transcribe a file; Notetaker meeting recorder with You/Others, echo gate + per-piece echo removal, CAM++ speaker counting, summaries; records Others on Mac and Linux; Linux bundled files load from `usr/lib/Silent Voice`; Mac/Linux unit tests in CI; models dropped from the store stay listed if downloaded). v0.1.14 released (background transcription on by default with a 7 MB punctuation-repair model, paste verification, learn-from-edits underlines, on-screen problem card, start/stop sounds, Esc cancel, Alt+Shift+Z paste-last). v0.1.13 (Settings > System > Logs: save/copy/open; one log line per paste). v0.1.12: macOS signed with the project's self-signed cert (Accessibility survives updates; `scripts/macos-signing.sh`), Cmd+V/Cmd+C sent on the main thread (fixed the post-dictation crash), AppImage keeps libwayland as a host fallback.
Home gained a 12-week dictation strip in the Status panel (heatmap + days
active / busiest day / words per dictation), the onboarding was rebuilt as a
left-rail flow that downloads the model in the background, and spoken fillers
("um", "uh") are now stripped from every transcript so Parakeet matches
Whisper. Model Store overhaul (live HF trending feed, per-row device-fit dots,
quant row picker), GECToR grammar pass, and the HF model browser are stable.
