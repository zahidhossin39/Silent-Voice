# Handoff — 2026-12-13

Start here when picking up Silent Voice in a new session or with another AI agent.
Read `CLAUDE.md` first (rules, commands), then this file.

## Where things stand

- **Released:** v0.4.0 is the Latest release on GitHub (published 2026-12-03),
  with Windows `.exe`, Linux `.deb` + AppImage, macOS `.dmg`, and `latest.json`
  for the in-app updater.
- **Branch:** all work is on `main`. `experiment-grammar` was merged (PR #2,
  100 commits) and deleted. Other branches still open: `mobile` (Android),
  `prototype/*` (4 experiments). Not merged on purpose.
- **Untracked:** the `mobile/` folder is not in git. Leave it alone unless asked.

## What v0.4.0 contains

1. **All 59 fixes** from `docs/app-review-2026-11-28.md` (every item ticked).
2. **Two blast-radius passes** (one with Gemini as a second reviewer), all findings fixed:
   - Hugging Face model ids are repo-scoped (`hf--owner--repo--file`), never
     collide with built-in catalog ids (`src/components/dashboard/hf/ids.ts`).
   - Deleting a local model holds the local-LLM lock until the file is gone.
   - Slow Tauri commands run off the main thread (`blocking()` helper in `lib.rs`).
   - Mac/Linux proofread popup closes after its fix; AT-SPI insert length fixed.
   - Linux crash cleanup reaps sidecars from any AppImage mount.
3. **CI on every branch + PR** (`.github/workflows/ci.yml`): typecheck, vitest,
   and the Rust tests via `scripts/rust-tests.ps1` (306 Rust + 80 vitest pass).
4. **Linux installer** runs `apt-get update` before installing the `.deb`
   (`scripts/install-linux.sh`), so stale package lists can't 404.

## Not tested yet (biggest risk)

On a real Mac or Linux machine, none of these have been run: the proofreading
fixes (popup, AT-SPI insert), hotkey/paste, TTS, per-app profiles, the updater.
CI only proves build + launch + transcribe there. Windows is well tested.

## Suggested next steps

- Get a Mac/Linux tester to try v0.4.0. If a week of daily use shows no new
  bugs, the next release can be **v1.0.0** (the user agreed to hold 1.0 until then).
- Postponed retro items: review-doc citations (function name + file:line),
  a perf rule for the reviewer.
- AUR publishing is ready but blocked (AUR signups closed) — see `docs/TODO-aur.md`.

## Gotchas learned this round

- **Mac release builds can stall:** GitHub's macOS arm64 runners sometimes time
  out ("not acquired by Runner"), and a rerun can wedge as un-cancellable
  "queued". Fix: delete the draft release and the remote tag, re-push the same
  tag → fresh run. Never publish a draft missing `latest.json` (updater breaks
  for everyone).
- **Ubuntu mirror flakes:** a `deb` CI failure with 404s on packages is the
  runner's stale apt list, not our code.
- **Repo has GitHub auto-merge disabled:** merge PRs manually after checks pass.
- **Disk full during Rust builds:** prune `target/debug/deps/.tmp*` and stale
  `incremental/silent_voice_lib-*` dirs.
- **Editing files from scripts:** use the Edit tool, not Python/PowerShell
  rewrites (backslashes and UTF-8 get garbled).

## User rules (short version)

Terse replies with a one-line why. PowerShell commands. Ask before every
`git push`. Never add a `Co-Authored-By: Claude` line. Commit at each verified
milestone. Never stop the dev app (`npm run tauri:dev`). Research goes to Gemini (agy).
