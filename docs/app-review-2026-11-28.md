# Silent Voice: whole-app review (2026-11-28)

Branch: `experiment-grammar` at `939e8d4`.

How the review was done:
- **Claude:** 10 parallel reviewers, one per section. Each read every file in its section from top to bottom. Then I checked every "important" finding against the real code myself.
- **Gemini 4 Hydrogen (XHigh):** a separate review of the whole repo, without seeing our findings. See [Gemini review](#gemini-review).
- **Logs:** both reviewers read `%APPDATA%\SilentVoice\logs` (2026-10-28 to 2026-11-28, about 600 dictations). See [What the logs show](#what-the-logs-show).

Rules for fixing:
- Fix one item (or one group) at a time.
- Write a test that fails first, fix, then run the full test suite.
- Before each fix, check what else uses the code being changed, so the fix breaks nothing else.
- Tick the box when the fix is done and verified.

Labels: ✅ = checked in code by Claude. 🔁 = Gemini found it too. 📜 = the logs show it. ❓ = can't test on Windows (Mac/Linux only).

---

## Tier 1: can lose data, send text to the wrong place, or break dictation

- [x] **1. History settings delete entries while you scroll** ✅
  `src/components/dashboard/History.tsx:60-68, 200-218, 271-275`, `shared/ScrollNumberPicker.tsx`, `stores/historyStore.ts:136-141`.
  Every value the number picker passes is saved, and saving runs the pruner, which deletes entries and recordings for good. Scrolling "History limit" from 100 down to 40 and back deletes entries 41-100. "Custom…" auto-delete starts at 7 days, so it deletes everything older than a week before you type your number. There is no confirm and no undo.
- [x] **2. Long dictations lose their ending (CoEdIT grammar pass)** ✅
  `src-tauri/src/coedit.rs:229`. Output stops at `min(input+16, 128)` tokens. The cut text passes every safety check and gets pasted.
- [x] **3. "Skip setup" during the onboarding mic test leaves the mic recording** ✅
  `src/components/onboarding/Onboarding.tsx:228-236`. The next hotkey press is ignored, and its release pastes everything said since onboarding.
- [x] **4. A failed new hotkey kills dictation** ✅ (2 reviewers) 🔁 ✅
  `src-tauri/src/lib.rs:640-648`, `Home.tsx:150-153`, `useRuntimeSync.ts:154`. The old key is removed first, the new one fails, and nothing rolls back. Home shows no error.
- [x] **5. A deleted cloud provider keeps getting your audio** ✅ (2 reviewers) ✅
  `stores/settingsStore.ts:246`, `hooks/useRuntimeSync.ts:134-137`. With no local model set, the backend is never told to stop using the deleted provider's URL and key.
- [x] **6. Two dictations close together: the first pastes into the wrong window** ✅ 🔁 ✅
  `system/hotkey.rs:738, 1244-1257, 1315`. `target_hwnd` (and `active_app`) are one shared value that the second dictation overwrites.
- [x] **7. The Windows "screen reader is on" flag stays on after a crash** ✅ ✅
  `system/inline_check.rs:240`. It is on right now on this PC. Other apps act as if a screen reader is running.
- [x] **8. The fix card swallows keys in every app for up to 20 s** ✅ ✅
  `system/squiggle.rs:310-324`. D, F, 1-3, Enter and Esc are eaten system-wide while the Alt+Shift+G card is open, even after you click away or keep typing.
- [x] **9. Fix all can garble text on deletions ("um" removal) and insertions** ✅ 🔁
  `system/inline_check.rs:1282, 1303-1318` (`wait_landed` passes before the keys land); `inline_check.rs:1264` + `range_for` (insertions skip the position check).
- [x] **10. The meeting AI agent (MCP) can lose or corrupt a meeting** ✅
  `mcp.rs:392-435`, `transcripts.rs:137-139`. Two saves at once overwrite each other, and both use the same temp file. `save_summary` overwrites the Overview with no undo.
- [x] **11. A cut-off record-only meeting looks finished at 5 minutes** ✅
  `mcp.rs:360-381`, `meeting_job.rs:145`. If you quit from the tray during recording, `duration_ms` is never set, so the agent stops after the first piece.
- [x] **12. Read-aloud wipes images, files and rich text from the clipboard** ✅ 🔁
  `system/tts.rs:88-105`. Paste keeps every format; read-aloud keeps plain text only.
- [x] **13. A big screenshot on the clipboard is lost after dictating**
  `system/paste.rs:109-111, 171-176`. The clipboard backup is dropped when it passes 64 MB (a 4K screenshot is about 66 MB because Windows lists it twice).
- [x] **14. History file can be wiped** ✅
  `history.rs:31-37, 82-93`. A parse error becomes an empty list and the next dictation saves over it. Two saves share one temp file.
- [x] **15. A stalled download hangs forever** ✅
  `models/downloader.rs:602-605, 679-690`. No timeout, Pause and Cancel do nothing, and a retry waits on a lock that is never released. Only a restart helps.
- [x] **16. Resumed downloads can mix two different files**
  `models/downloader.rs:618-622, 656-673`. A `.part` file from repo A is continued from repo B when both use the same file name.
- [x] **17. Mac/Linux: voice detector, GECToR and CoEdIT never load** ✅ ❓
  `src-tauri/src/onnx.rs:15` looks only for `onnxruntime.dll`.
- [x] **18. Mac: password fields are not protected from the checker** ✅ ❓
  `ax.rs:247-250` checks the role, not the subrole `AXSecureTextField`.

## Tier 2: wrong results, slow, or confusing

- [x] **19. One filler chunk turns off background transcription for the rest of the dictation** ✅ 📜
  `audio/segmenter.rs:208-214`. In the logs, all 10 times this happened, you then waited 4.5-30 s after release (tails of 21-117 s of audio). It explains 10 of the 13 slow long dictations.
- [x] **20. A non-Latin vocabulary misses the preloaded whisper server**
  `transcription/whisper.rs:158 vs 378/401`. The preload builds a different server key, so the first dictation reloads the model.
- [x] **21. A dead whisper-server makes dictation wait 120 s** 🔁
  `transcription/server.rs:133-146`. It never checks whether the process already exited.
- [x] **22. Keep-warm decode runs without the engine lock** ✅
  `lib.rs:1821-1832`. It can overlap a meeting or file transcription on the same recognizer.
- [x] **23. Qwen3-ASR restarts llama-server without taking the shared turn** 🔁
  `llm/llama.rs:267-283`. A meeting piece and a local-AI dictation knock each other out.
- [x] **24. Text formatting mistakes** ✅
  `system/textfmt.rs`:
  - "Sign up at github.com" → "Sign up@github.com" (`:668-699`)
  - "twenty. Five years" → "25 years" (`:209-223`)
  - "underscore the importance", "at sign language" (`:549-582`)
  - "bite the bullet" → a list break (`:773`)
  - "i.e." → "I.e. This" (`:929-949`)
- [x] **25. Snippet replacement eats the following "?" or ","**
  `system/hotkey.rs:166-175`.
- [x] **26. A GECToR insertion deletes the punctuation before it** ✅ 🔁
  `proofread.rs:306-310`. Example: "home. Was" → "homeI Was".
- [x] **27. CoEdIT silently drops characters its vocabulary doesn't know**
  `coedit.rs:176, 299`.
- [x] **28. Changing GECToR sensitivity keeps the old underlines** ✅ 🔁
  `gector.rs:165-169`.
- [x] **29. The GECToR cache empties itself every 256 sentences, then re-checks everything**
  `gector.rs:621-627`.
- [x] **30. Underlines in the wrong spot after emoji**
  `inline_check.rs:1054, 1458-1463`. Offsets are counted in Unicode characters, but apps count differently.
- [x] **31. Fix all capitalizes mid-sentence words at the top of a scrolled field**
  `inline_check.rs:1015-1019, 1385-1411`.
- [x] **32. A CoEdIT reload blocks underlines for about 9 s; Alt+Shift+G and the mouse hook stay on when proofreading is off** ✅
- [x] **33. Onboarding problems:** 🔁
  - download progress stays at 0% (`Onboarding.tsx:142-150`)
  - a failed download is never shown (`:143-144`)
  - a hotkey conflict is never shown (`:62, 378-385`)
  - a model is picked before it is downloaded (`:263-266`)
  - the download can start before the hardware scan finishes (`:68-70`)
- [x] **34. Tabbing through the hotkey recorder sets the hotkey to Tab** 🔁
  `shared/HotkeyRecorder.tsx:170-172`.
- [x] **35. Voice "Preview" plays the active voice, not the one in the row** 🔁
  `ModelStore.tsx:273-284`, `tts.rs:165-181`.
- [x] **36. The style editor closes and loses edits when a drag-select ends outside it; Esc in its dropdown closes the whole editor**
  `Modes.tsx:341-344, 284-290, 527-543`.
- [x] **37. The style editor's "Test" uses the wrong model** 🔁
  `Modes.tsx:314-318`.
- [x] **38. Summarize silently falls back to a cloud model when the chosen local model was deleted**
  `MeetingOverview.tsx:67`.
- [x] **39. A model in use can be removed with no warning; the Hugging Face detail page removes on one click**
  `hf/HfBrowser.tsx:741-1335`.
- [x] **40. Two Hugging Face models with the same file name overwrite each other**
  `hf/HfBrowser.tsx:1142-1151`.
- [x] **41. Old API keys stay in a hidden localStorage copy**
  `stores/tauriStorage.ts:23-61`.
- [x] **42. Slow commands run on the main thread and freeze the window**
  `lib.rs:342-344, 1067-1100` (`copy_diagnostics` and the meeting list).
- [x] **43. Tar archive symlinks can write outside the models folder** (needs a tampered archive) ✅
  `models/downloader.rs:238-249`.
- [x] **44. Mac/Linux: orphan whisper-server is never cleaned up after a crash** ❓
  `system/job.rs:188-192`.
- [x] **45. Linux inline checker never sees a focused field; non-ASCII fixes get cut** ❓ 🔁
  `atspi.rs:331-340, 599-607`.
- [x] **46. Mac: clicking the suggestion popup can't apply a fix** ❓
  `inline_unix.rs:186-193`.
- [x] **47. Mac: whole field text read with no size cap** ❓
  `ax.rs:274`.
- [x] **48. A personal-looking email address in a code comment** ✅
  `src/types/index.ts:165`.

- [x] **49. Cloud speech-to-text never falls back to Parakeet/Moonshine/SenseVoice when the cloud fails** ✅ (Gemini)
  `transcription/whisper.rs:48` checks only for a Whisper `ggml-*.bin` file. Also `:38` sends the vocabulary prompt even when "Use custom vocabulary" is off.
- [x] **50. A stale chunk failure from the last dictation can switch off chunking for the new one** ✅ (Gemini)
  `audio/segmenter.rs:222` sets `failed` without the `is_current` check that `commit` has. Overlapping chunks also share one `chunk.wav` (`:266`).
- [x] **51. Startup preloads `base.en` (never downloaded) when settings arrive late** ✅ 📜 (Gemini)
  `lib.rs:139, 1788-1798`. 8 startups in the logs did this, so the first dictation after them was cold.
- [x] **52. Changing a meeting's People count twice runs two speaker passes; the slower one wins** (Gemini)
  `lib.rs:1067-1078`, `meeting_job.rs:344-424`.
- [x] **53. Read-aloud can drop Pause/Stop pressed during synthesis** (Gemini)
  `system/tts.rs:334-363`.
- [x] **54. Settings voice list hides voices downloaded from the Hugging Face store** (Gemini)
  `settings/catalog.tsx:601-645`.
- [x] **55. Cancelling an update leaves "Updating…" until the download ends** (Gemini)
  `stores/updateStore.ts:43-84`.
- [x] **56. Cancelling a paused speaker-model or Qwen3-ASR download leaves `.part` files** (Gemini)
  `models/downloader.rs:298-488`.
- [x] **57. The suggestion popup is cut off at the right screen edge and flips on a monitor placed above the main one** (Gemini)
  `system/squiggle.rs:1068-1072, 1214-1218`.
- [x] **58. Rare panics: CoEdIT on NaN scores (`coedit.rs:288`), and snippets with unusual non-ASCII case (`hotkey.rs:165`)** (Gemini)
- [x] **59. Clipboard file-copy leaks memory handles on an error path** (Gemini; Claude's reviewer called this file fine)
  `system/clipboard_file.rs:56-105`.

## Tier 3: minor

Each of these is in the [section reports](#appendix-section-reports) with its failure scenario. Examples:
- The streak count breaks across a daylight-saving change.
- Preview results are cached even when they are errors.
- The seek bar floods requests while dragging.
- The pill menu doesn't close.
- Audio keeps playing after you leave History.
- "Copied" shows when diagnostics failed.
- The Wayland `wtype` path sends newlines as Enter.
- Linux AppImage autostart breaks after a reboot.
- The pill hides in the middle of recording.
- Deleting a meeting leaves the agent's audio pieces on disk.
- The meeting job slot stays stuck after a save error.
- The live-meeting queue grows without limit.
- `content: null` replies fail to parse.
- Undoing the agent also undoes your rename.

---

## What the logs show

Period: 2026-10-28 → 2026-11-28. About 595 dictations. Median time from release to paste is 0.7 s, the slowest 10% take 2.6 s or more, and the maximum was 79.6 s.

| What | How often | Cause | Status |
|---|---|---|---|
| Long dictations slow after release (4.5–30 s) | 10 of the 13 slowest | Item 19: one chunk that looks like filler stops background transcription | **open** |
| `fix failed: the selection never landed` | 11, all on 11-28 between 05:00 and 05:01 | The "ok" → "OK" bug | fixed in `939e8d4` (05:26); none since |
| `segment … transcribed empty — words may be lost` | 5 (in meetings, file transcription and long dictations) | An 8–10 s speech segment came back empty even after the padded retry | **open, needs a look**: words may really be lost |
| `paste: verify: missing` | 3 of 589 pastes | 2 were pastes into Silent Voice's own window; 1 in Chrome | minor (false alarm in our own window) |
| `Protected field detected` | 4, in a row on 11-24 | UIA reported a password field in `shellhost.exe` (a Windows sign-in or credentials prompt) | working as designed |
| `The active window changed before pasting` | 1 | You switched windows during a 4.2 s dictation | working as designed |
| Decode slower than real time (ratio 1–3.5) | some days around 11-04 | The PC was busy; the 79.6 s case was a 22 s clip | watch it; this is not a code bug |
| Startup preload of `base.en`, which was never downloaded | 8 startups | Item 51 | **open** |
| Underlines slow to appear: lint up to 10.8 s, clarity rewrites up to 8.8 s (Gemini) | occasional | Heavy CPU passes (GECToR/CoEdIT) on the watcher | **open**: ties to items 29 and 32 |
| Inline checker read glitches (`cleared after 3 consecutive transient misses`, `GetText failed`) | ~766 clears | UIA reads fail for a moment; underlines flicker | low |

The logs contain no crashes, panics, or "chunk STT failed" errors.

---

## Gemini review

Gemini 4 Hydrogen (XHigh) read 149 files (69 Rust, 77 frontend, plus config) and both logs. It reported 22 code findings and 7 log findings.

**Where Gemini and Claude agree** (marked 🔁 above): items 4, 6, 9, 12, 21, 23, 26, 28, 33, 34, 35, 37 and 45, plus the log findings on the "ok" fix failures, empty segments and slow tails.

**Found only by Gemini, then checked by Claude:** items 49-59. Items 49, 50 and 51 are confirmed in the code and the logs.

**Gemini ranked higher than Claude:**
- **Item 26** (GECToR insertion deletes punctuation): Gemini rates it critical.
- **Item 6** (overlapping dictations): Gemini adds that the first dictation's AI mode can also come from the wrong app, and that the pill goes idle during the second recording.

**Found only by Claude** (Gemini missed them): items 1, 2, 3, 5, 7, 8, 10, 11, 13-18, 22 and 24. Item 1, the History pickers deleting data, is the most serious problem in the whole review.

**Disagreements:**
- **Item 59:** Claude's reviewer said the clipboard handles are freed correctly; Gemini says an early error path leaks them. Check this when we get to it.
- **Pill size 58 vs 68:** Gemini flags it. Claude's reviewer called it harmless because it resizes only once at startup. Not listed as a problem.

---

## Appendix: section reports

These are the full reports from the 10 Claude reviewers, unedited. Each item has a severity, the file and line, the problem, a concrete failure scenario, a suggested fix, and a confidence level.


### Dashboard pages

```text
COVERAGE (all 12 top-level .ts/.tsx files in src/components/dashboard/, each read top to bottom)
- ApiKeys.tsx: 37 lines, read fully: yes
- Guide.tsx: 471, yes
- History.tsx: 396, yes
- Home.tsx: 655, yes
- MeetingOverview.tsx: 354, yes
- ModelStore.tsx: 473, yes
- Modes.tsx: 681, yes
- Notetaker.tsx: 1355, yes (read in 4 pages)
- Progress.tsx: 392, yes
- Settings.tsx: 152, yes
- Theme.tsx: 360, yes
- Transcribe.tsx: 398, yes
To confirm call paths I also opened: shared/ScrollNumberPicker.tsx, stores/historyStore.ts (prune/reprune), stores/settingsStore.ts (defaults, deleteMode), stores/statsStore.ts (day keys), hooks/useRuntimeSync.ts, services/tauriBridge.ts, and in Rust: lib.rs set_hotkey / tts_speak_text / meeting_stop, system/tts.rs speak_text, transcribe_job.rs, meeting_job.rs.

FINDINGS

1. Severity: critical | src/components/dashboard/History.tsx:213-218, 200-203, 60-68 (also 271-275 for audio) | Problem: Every change to the retention or limit controls is saved right away, and the effect at 60-68 then calls `reprune()`, which deletes history entries for good (historyStore.ts:136-141 saves the shortened list to history.json). The ScrollNumberPicker saves every step it passes through (ScrollNumberPicker.tsx `commit` on each wheel, drag or arrow step), so values you only scroll past also delete data. The "Recordings to keep" picker does the same with audio files through `pruneAudioClips(v)`. | Failure scenario: The user wants to keep 6 months and picks "Custom…" in Auto-delete. The custom value defaults to 7 days (settingsStore.ts:123-124), so everything older than 7 days is deleted at once, before they can type 6 months. Another case: they scroll History limit from 100 down to 40 to "see", then back to 100. Entries 41-100 are already gone. Recordings work the same way: scroll 200 → 20 → 200 and 180 audio clips are deleted. No confirmation, no undo. | Suggested fix: Apply destructive pruning only on an explicit commit (picker closes, or an "Apply" button), with a confirm showing how many entries or clips will be deleted. | Confidence: high

2. Severity: important | src/components/dashboard/Home.tsx:150-153 (also Settings.tsx:68-76) | Problem: Both pages save the new hotkey to settings before the backend has registered it. Rust `set_hotkey` (lib.rs:636-647) unregisters the old shortcut first. If registering the new one fails, it returns Err and never re-registers the old one. Home never calls `setHotkey` itself: useRuntimeSync.ts:154 does, and swallows the error with `.catch(() => {})`. | Failure scenario: On Home the user clicks the hotkey and presses a combo another app owns (say Ctrl+Alt+Space). Home shows the new keys and "Ready to dictate". Push-to-talk is now dead: the old hotkey is gone and the new one never registered. No error appears, and it retries the bad key on every launch. In Settings an error does show, but the bad key stays saved and the old one is still unregistered. | Suggested fix: Call `setHotkey` first and save to settings only if it succeeds, showing the error on Home too. In Rust, re-register the previous shortcut on failure, as `set_paste_last_hotkey` already does at lib.rs:672-674. | Confidence: high

3. Severity: important | src/components/dashboard/ModelStore.tsx:273-284 (278) | Problem: The Preview button on a voice that isn't the one in use calls `ttsSpeakText(sample)`. That backend command (system/tts.rs:165-181) always speaks with the ACTIVE voice from config, not the voice in that row. The sample text is picked from the previewed voice's language. | Failure scenario: The active voice is English Amy. The user clicks Preview on a downloaded Bangla voice. They hear Amy reading Bangla text as gibberish, so the Bangla voice seems broken. Previewing any English voice always sounds like the current voice, so comparing voices is impossible. "Playing…" also only flashes, because the command returns before playback ends. | Suggested fix: Add a backend command that speaks with a given voice id (for example `tts_preview(voice_id, text)`) and call it from the row. | Confidence: high

4. Severity: important | src/components/dashboard/Modes.tsx:341-344 | Problem: The style editor closes (`onClick={onCancel}`) on any click event whose target is the backdrop. When mousedown is inside the dialog and mouseup is over the backdrop, the browser sends the click to the nearest common ancestor, which is the backdrop. The inner `stopPropagation` doesn't help. | Failure scenario: The user writes a long instruction prompt, then drag-selects text in the textarea and lets go of the mouse just outside the dialog. The editor closes and every unsaved edit is lost. | Suggested fix: Close only when both mousedown and click land on the backdrop (track `e.target === e.currentTarget` on mousedown), or ask before discarding a changed draft. | Confidence: high

5. Severity: minor | src/components/dashboard/Modes.tsx:284-290 together with 527-543 | Problem: The Editor and its local ModelPicker each add a window `keydown` Escape listener. One Esc fires both. | Failure scenario: The user edits a style, opens the "Local model" dropdown and presses Esc to close just the dropdown. The whole editor closes too and the edits are lost. | Suggested fix: Have the ModelPicker's Esc handler call `stopPropagation`/`stopImmediatePropagation`, or let the Editor ignore Esc while a child dropdown is open. | Confidence: high

6. Severity: important | src/components/dashboard/Modes.tsx:314-318 | Problem: "Test" in the editor calls `apiGenerate` with `provider.model`, ignoring the model the user just picked (`mode.api_model`). The card's Preview (line 52) correctly uses `m.api_model || p.model`. | Failure scenario: A provider's default `model` is a speech model (e.g. whisper-1, set up for STT) or just a different chat model. The user picks gpt-4o-mini in the editor's Model picker and clicks Test. The test runs against the wrong model and errors or shows misleading output, even though the saved style would work. | Suggested fix: Use `mode.api_model || provider.model` in `runTest`. | Confidence: high

7. Severity: important | src/components/dashboard/MeetingOverview.tsx:67 | Problem: `chosen = choices.find(key) ?? choices[0]`. If the saved summary choice no longer exists, Summarize silently falls back to the first choice, and cloud providers are listed first (lines 30-44). The Overview text only says "the summary model from Notetaker settings". The same happens briefly on mount: `local` is `[]` until `listDownloadedLlm` resolves. | Failure scenario: The user picked an on-device model for privacy, later deletes it in the Model Store, then clicks Summarize on a confidential meeting. The whole transcript is sent to their configured cloud provider (e.g. OpenAI) with no notice. | Suggested fix: When the saved choice is missing, return `undefined` (so the "Choose a summary model" path shows) instead of falling back to `choices[0]`. | Confidence: medium

8. Severity: minor | src/components/dashboard/Modes.tsx:45 (and 56-58) | Problem: `runPreview` returns early whenever `previews[m.id]` exists. Error results are cached as `"Error: …"`, and results are keyed only by mode id. | Failure scenario: Preview fails (provider key wrong, model not loaded). The user fixes the provider or edits the style's prompt and clicks Preview again. Nothing happens and the old error or old output stays until the page is left. | Suggested fix: Don't cache errors, and clear `previews[id]` when that mode is saved (or key the cache by prompt + model). | Confidence: high

9. Severity: minor | src/components/dashboard/Progress.tsx:92 and 97 | Problem: Day keys are local-midnight timestamps (statsStore.ts:28), but the streak loops step by a fixed `DAY = 86_400_000` ms. Across a DST change, local midnights are 23 or 25 hours apart, so `ms - DAY` / `ms + n*DAY` miss the key. | Failure scenario: A user in a DST region (US/EU; the app ships on macOS/Linux too) dictates every day through the clock change. "Current run" drops back to the days since the change, and "Best run" splits in two. | Suggested fix: Step with `Date.setDate(d.getDate() ± 1)` and re-zero the hours instead of adding fixed milliseconds. | Confidence: high

10. Severity: minor | src/components/dashboard/Notetaker.tsx:1251 (with usePlayer 1192-1203) | Problem: The seek bar calls `player.playFrom(value)` on every `onChange` while dragging. Each call starts a `meetingAudioClip` IPC for a 2-minute mixed WAV (about 4 MB, given the comment's ~115 MB/hour). Superseded runs are dropped only after their bytes arrive. | Failure scenario: Scrubbing across a one-hour meeting fires dozens of clip reads and decodes. Playback lags or stutters and the UI hitches before audio starts at the final position. | Suggested fix: Update `pos` while dragging and call `playFrom` only on release (pointerup/change end), or debounce. | Confidence: medium

11. Severity: minor | src/components/dashboard/MeetingOverview.tsx:101-116 | Problem: `busy` is local state, and MeetingPanel is keyed by meeting id (Notetaker.tsx:480). Switching meetings unmounts it while `meetingSummarize` keeps running. | Failure scenario: The user starts a summary of a long meeting with the local model (minutes), opens another meeting, then comes back. The button shows "Summarize" again. Clicking it starts a second summarization of the same meeting on llama-server, which doubles the wait and work. | Suggested fix: Track in-flight summaries by meeting id at the Notetaker level (or in a store) and disable the button while one is pending. | Confidence: medium

12. Severity: minor | src/components/dashboard/Modes.tsx:219-225 | Problem: Delete on a custom style removes it immediately, with no confirmation and no undo, and it sits right beside Edit. | Failure scenario: The user misclicks Delete instead of Edit and their custom prompt is gone for good. | Suggested fix: Use the existing ConfirmDialog (as ApiKeys/History do) or offer an undo toast. | Confidence: high

13. Severity: minor | src/components/dashboard/Notetaker.tsx:166-175 | Problem: The search effect re-runs only on `[query, list.length]`. When a meeting's text changes (a live meeting adds lines, a re-transcribe finishes, an MCP agent saves a transcript picked up by `reload`), the list length stays the same and results go stale. `meetingsSearch` rejections are also unhandled. | Failure scenario: The user searches "budget" during or after a meeting. The meeting that just mentioned it (or was just transcribed by an agent) doesn't appear until they edit the query. | Suggested fix: Re-run the search on transcript updates (for example a version counter bumped in `upsert`/`reload`) and add a `.catch`. | Confidence: medium

CLEAN
- XSS: no dangerouslySetInnerHTML in any of these files. Transcripts, meeting summaries (`renderNotes` builds React text nodes), model/voice labels, LLM preview output and error strings all render as text.
- URL handling: no URLs from data are opened in this section. The Piper download URLs in ModelStore are built from a fixed HF prefix plus catalog paths and only passed to the download store.
- Listener and interval cleanup: Home level listener and accessibility poll, History Esc and coachmark timer, RecordingPill interval, Notetaker focus/visibility and `transcript://update` listeners, Transcribe drag-drop (with cancelled guard), and the confirm-timeout timers all clean up.
- Async races on the open transcript: Notetaker and Transcribe guard `transcriptGet` with `cancelled`/`selectedRef`, and `onSummarized` checks the id.
- Meeting player: the run-token cancels stale playback, object URLs are revoked, and audio stops on unmount or id change.
- Destructive meeting actions: delete (two-step), Transcribe again (two-step confirm), Undo agent (two-step) and Clear all history (ConfirmDialog) are all confirmed. Cloud-provider removal (ApiKeys) is confirmed.
- Shared job slot: the file-transcribe and meeting start/resume errors from the backend ("one job at a time") reach the page's error state.
- Settings.tsx: autostart is synced from the registry, and topic/advanced-card state persists correctly.
- Theme.tsx and Guide.tsx: static or settings-only. No issues.
- Home stats strip and Progress year grid: day iteration uses `setDate`, which handles DST correctly. Only the streak loops in finding 9 don't.
```

### Overlay, onboarding, shared components

```text
COVERAGE (all read top to bottom):
- src/components/overlay/OverlayApp.tsx — 181 lines — read fully: yes
- src/components/overlay/RecordingOverlay.tsx — 144 — yes
- src/components/overlay/NoticeCard.tsx — 126 — yes
- src/components/overlay/SquiggleOverlay.tsx — 93 — yes
- src/components/overlay/SquigglePopup.tsx — 119 — yes
- src/components/overlay/squiggleColors.ts — 4 — yes
- src/components/onboarding/Onboarding.tsx — 491 — yes
- src/components/shared/ConfirmDialog.tsx — 70 — yes
- src/components/shared/HotkeyRecorder.tsx — 238 — yes
- src/components/shared/NavIcons.tsx — 152 — yes
- src/components/shared/Page.tsx — 35 — yes
- src/components/shared/ProviderLogo.tsx — 252 — yes
- src/components/shared/ScrollNumberPicker.tsx — 281 — yes
- src/components/shared/Select.tsx — 124 — yes
- src/components/shared/ThemeSwitch.tsx — 95 — yes
- src/components/shared/Titlebar.tsx — 106 — yes
- src/components/shared/TranscriptCard.tsx — 532 — yes
- src/components/shared/TranscriptHeader.tsx — 192 — yes
- src/components/shared/TranscriptList.tsx — 137 — yes
- src/components/shared/WaveformVisualizer.tsx — 76 — yes
To check how this code is called, I also read: App.tsx, hooks/usePipeline.ts, hooks/useRuntimeSync.ts, hooks/useHardwareInfo.ts, the relevant parts of stores/modelStore.ts, stores/historyStore.ts and services/tauriBridge.ts, plus these Rust files: lib.rs (start_recording, stop_and_transcribe, mic probe, inline_fix), system/hotkey.rs (on_pressed, start_capture, on_released, finalize_recording), system/overlay.rs, system/squiggle_overlay.rs, system/inline_unix.rs. I also read HANDBOOK §8 and §9.

FINDINGS:

1. Severity: important | src/components/onboarding/Onboarding.tsx:228-236 (with 94-105, 115-124) | Problem: "Skip setup" stays clickable while the self-test is recording; only Back and Continue are disabled (lines 449 and 456). finish() never stops the recorder. The Rust recorder stays open in `state.recorder`. | Failure scenario: At step 4 the user clicks "Record a test", changes their mind and clicks "Skip setup". The dashboard opens, but the mic keeps recording silently: there is no pill and no level loop, because those only start in start_capture. Later the user holds their hotkey to dictate. on_pressed sees `recording == true` and returns early (hotkey.rs:289-307), with no beep and no pill. On release, finalize_recording takes the old recorder (hotkey.rs:747-751), then transcribes and pastes everything said since onboarding into the focused app. | Suggested fix: disable "Skip setup" while selfTestRecording/selfTesting is true, or have finish() discard the recording first (stopAndTranscribe, or a cancel command) before setting onboarded. | Confidence: high

2. Severity: important | src/components/onboarding/Onboarding.tsx:142-150, 197-207 (cause: App.tsx:105 + 153, usePipeline.ts:68-70) | Problem: The only `download://progress` listener (applyDownloadProgress) lives in usePipeline. usePipeline is mounted only inside <Dashboard>, which does not render during onboarding. The onboarding rail only ever sees the startProgress() seed, where downloaded_bytes is 0. | Failure scenario: The user clicks "Download and continue" on Parakeet (640 MB). For the whole download the rail shows "0% · 640 MB left". It then jumps to "Ready" when the invoke resolves. On a slow link it looks hung, so users click Skip or quit and restart mid-download. | Suggested fix: subscribe to `download://progress` → applyDownloadProgress at App level (or inside Onboarding), not only in Dashboard. | Confidence: high

3. Severity: important | src/components/onboarding/Onboarding.tsx:143-144, 189, 412-416, 473-478 (store: modelStore.ts:129-135) | Problem: When a download fails, the store sets status "error", but onboarding only checks "downloading" or downloaded. The error is never shown and there is no retry. | Failure scenario: The user is offline, or the HF URL fails. The rail quietly falls back to the "Your PC" box. Step 4 says "Your model is still downloading — watch the rail" forever. Step 5 says dictation "will work as soon as it finishes". active_stt_model is already set to the missing model, so the first dictation fails with an engine error instead of a clear "download failed". | Suggested fix: handle `selDl?.status === "error"` in the rail and in step 4: show `selDl.error` with a Retry button that calls download(selectedId). | Confidence: high

4. Severity: important | src/components/shared/HotkeyRecorder.tsx:170-172 with 120-147 | Problem: Focusing the recorder (onFocus) starts capture. The capture keydown handler calls preventDefault and accepts "Tab" (it is in SUPPORTED_NAMED_MAIN, line 38). So tabbing through the control records Tab as the hotkey. | Failure scenario: A keyboard user tabs through onboarding step 3 or Settings. Focus lands on the recorder and capture starts. Their next Tab press (to reach the Quick picks) sets the push-to-talk hotkey to bare "Tab" (Shift+Tab gives "Shift+Tab"). Once registered, Tab stops working system-wide, and only a small warning line hints at why. | Suggested fix: start capture on click/Enter/Space only (drop onFocus → setRecording), or treat Tab/Shift+Tab during capture as "cancel and move focus" rather than a hotkey. | Confidence: high

5. Severity: important | src/components/onboarding/Onboarding.tsx:62, 378-385 (and hooks/useRuntimeSync.ts:153-155) | Problem: Onboarding's hotkeyError is only ever set to null, and onboarding never calls setHotkey. Registration first happens after finish, in useRuntimeSync, which swallows the error with `.catch(() => {})`. Settings shows the conflict message (Settings.tsx:68-75); onboarding never does. | Failure scenario: In onboarding the user picks a combo another app already owns. Step 5 says "You're all set — hold X anywhere". Registration fails silently and pressing the key does nothing, with no message anywhere. | Suggested fix: in the onboarding onChange, `await setHotkey(accelerator)` and set hotkeyError on failure, as Settings does. | Confidence: high

6. Severity: minor | src/components/onboarding/Onboarding.tsx:68-70, 250-254 vs 304-316, 142 | Problem: The "Download and continue" button is rendered while hardware is still loading. selectedId is then recommendId(null) = parakeet. Once hardware arrives, recommendedId (and so selectedId, since choice is still null) changes, but the download already started under the old id. | Failure scenario: The user clicks the button during "Scanning your device…". Parakeet downloads and becomes active_stt_model. Hardware then resolves to tiny.en (≤3 cores) or distil (GPU), and selectedId changes. The rail now tracks a model that is not downloading, shows "Your PC", and hides the real download. A low-end PC also gets the 640 MB model instead of the recommended tiny one. | Suggested fix: disable the button while `loading`, or pin choice to selectedId when the button is clicked. | Confidence: medium

7. Severity: minor | src/components/overlay/OverlayApp.tsx:94-97, 102-115 | Problem: The right-click menu only closes through its own buttons. Clicking away, losing focus or starting a dictation does not close it, and while menuOpen is true the pill content (recording/processing/done) is replaced by the menu. | Failure scenario: The user right-clicks the pill, then clicks back into their editor without choosing an item. A 190×152 menu stays on screen, and their next dictation gets no recording or processing feedback until they click "Dismiss menu". | Suggested fix: close the menu on window blur/mouseleave, and on any pipeline://state change other than idle. | Confidence: medium

8. Severity: minor | src/components/shared/TranscriptCard.tsx:187-191, 285-298 | Problem: Unmount revokes the blob URL but never pauses the Audio element, and a playing HTMLAudioElement keeps playing with no owner. | Failure scenario: The user plays a long clip in History, then deletes that entry or switches page. The audio keeps playing to the end with no control left to stop it. | Suggested fix: add an unmount cleanup that calls `audioRef.current?.pause()` and clears its src. | Confidence: medium-high

9. Severity: minor | src/components/overlay/SquigglePopup.tsx:43-47, 94 | Problem: choose() sets busy=true and ignores applyInlineFix's boolean. That is false when the text moved (lib.rs:609-615; the bridge also returns false on error). busy only resets on the next `squiggle://popup` event, and inline_unix.rs:203-205 re-emits only when the hovered squiggle changes. | Failure scenario: On Mac/Linux the user keeps typing, then clicks a suggestion. The fix is refused, every suggestion button stays disabled, and nothing explains why until the pointer leaves and comes back. | Suggested fix: `if (!(await applyInlineFix(...))) setBusy(false)` and show a short "Text changed — try again" note. | Confidence: high

10. Severity: minor | src/components/onboarding/Onboarding.tsx:263-266 with 107-113, 228-236 | Problem: Clicking a model card immediately writes active_stt_model, before any download starts. | Failure scenario: The user taps "Distil large", then clicks "Skip setup". active_stt_model points at a model that was never downloaded. The friendly "No speech model selected yet — open the Model Store" guard (hotkey.rs:327) only fires for an empty id, so the first dictation shows a raw engine/model error instead. | Suggested fix: only write active_stt_model in the "Download and continue" handler (line 307), not on card click. | Confidence: medium

11. Severity: minor | src/components/overlay/NoticeCard.tsx:57-60 | Problem: copyDiagnostics() returns "" on failure (tauriBridge.ts:290-297), and act() still copies that and shows "Copied". | Failure scenario: Diagnostics collection fails. The card says "Copied", and the user pastes an empty bug report. | Suggested fix: if the result is empty, show "Couldn't collect logs" rather than "Copied". | Confidence: medium

CLEAN:
- XSS: nothing in this section renders HTML. Transcripts, notice title/body, squiggle message/suggestions and model labels are all React text nodes. The only dangerouslySetInnerHTML in components is dashboard/hf/SimpleMarkdown.tsx, which is outside this section.
- Tauri listeners: every listenEvent in OverlayApp, NoticeCard, SquiggleOverlay, SquigglePopup and Onboarding's mic://level is unlistened on cleanup. Titlebar's onResized is unlistened too.
- DOM listeners and timers: HotkeyRecorder, ConfirmDialog, Select, ScrollNumberPicker (wheel, drag, click-away, rAF) and TranscriptHeader all remove what they add. NoticeCard clears its timer per notice.
- Pill render cost: level events arrive every 60 ms only while recording (hotkey.rs:419-442), so about 2 cheap renders per tick, which is fine. hist resets on every non-recording state, so no stale bars after cancel or error.
- Overlay hard rules respected: fixed pill, only menu/TTS-bar resizes, CSS transitions inside the window. One note, not a finding: OverlayApp's PILL is 58×22 while overlay.rs and the comments say 68×22, so the frontend shrinks the window once on mount. Harmless.
- Mic probe in onboarding: starts only on step 2 and stops on leave or device change. The Rust start stops any old probe first.
- Squiggle overlay is click-through, pointer-events none, keyed per item. Its colours match the Windows renderer.
- ConfirmDialog, Page, ThemeSwitch, Select, ScrollNumberPicker, ProviderLogo, NavIcons, WaveformVisualizer and TranscriptList (undo window, search memo): no concrete bugs found.
```

### Meetings, MCP, LLM, TTS

```text
COVERAGE:
- src-tauri/src/meeting_job.rs: 903 lines, read fully: yes
- src-tauri/src/transcribe_job.rs: 583 lines, read fully: yes
- src-tauri/src/transcripts.rs: 576 lines, read fully: yes
- src-tauri/src/meeting_summary.rs: 294 lines, read fully: yes
- src-tauri/src/mcp.rs: 682 lines, read fully: yes
- src-tauri/src/llm/mod.rs: 2 lines, read fully: yes
- src-tauri/src/llm/llama.rs: 316 lines, read fully: yes
- src-tauri/src/llm/openai.rs: 436 lines, read fully: yes
- src-tauri/src/system/tts.rs: 365 lines, read fully: yes
I also read these to check how the code is called: CLAUDE.md, docs/adr/0003, HANDBOOK §17–18, lib.rs (commands at 975–1190, 265–317, 1955–1973), tray.rs:50, paste.rs:100–219, whisper.rs:80–129, tauriBridge.ts:965–984, diarize.rs:73/206, Cargo.toml's release profile, and rmcp-3.11.0 service.rs (each request runs in its own spawned task, line 1669).

FINDINGS:

1. Severity: important | src-tauri/src/mcp.rs:392-421 (save_lines), mcp.rs:425-435 (save_overview), transcripts.rs:137-139 | Problem: rmcp handles each request in its own task (service.rs:1669), on a 2-worker multi-thread runtime. So two save calls can run their load → change → save at the same time with no lock. All saves for a meeting also share one temp file name, `{id}.json.tmp`. | Failure scenario: Claude Code sends two `save_transcript mode:"append"` calls in parallel (for example the "you" and "others" pieces). Both load the same lines. The last rename wins, so one batch of lines is silently lost even though both calls return ok. If the two writes to the shared `.tmp` overlap, the first rename can move a half-written file into `{id}.json`. Then `all_in` skips the unparsable file and `load_in` fails, so the meeting disappears from the Notetaker and from MCP (the WAVs stay). The same happens with `save_summary` running alongside `save_transcript`. | Suggested fix: hold a process-wide Mutex around load-modify-save in save_lines/save_overview and give each temp file a unique name (pid plus a counter). | Confidence: high (race), medium (corruption timing)

2. Severity: important | src-tauri/src/mcp.rs:360-381 (with meeting_job.rs:145, transcripts.rs:295, tray.rs:50) | Problem: `duration_ms` is only set when the record worker finishes cleanly. A meeting cut short by tray Quit (`app.exit(0)` does not stop the meeting), a crash, an updater install or a shutdown keeps `duration_ms: None`. `mark_interrupted` then marks it Stopped but never fills the length in. With `total = 0`, `audio_piece` always returns `next_start_ms: None`, and `to_line` skips the time-range check. | Failure scenario: the user quits from the tray during a 1-hour record-only meeting and relaunches. The meeting is Stopped with no duration. An agent follows the tool description ("call again from next_start_ms until it is absent"), gets 0–5 min with no next piece, saves that, and the meeting is marked Done with 55 minutes missing. The `end_ms` it reports also runs past the real audio. Interrupted record-only meetings also never show under status "recorded", which is the filter the prompt tells agents to use. | Suggested fix: in mcp.rs, fall back to `done_ms`, or the WAV's real length via hound, when `duration_ms` is None; also set `duration_ms = done_ms` in mark_interrupted. | Confidence: high

3. Severity: important | src-tauri/src/mcp.rs:425-436 | Problem: `save_overview` never calls `keep_undo` and does not change `model_id`. The Notetaker shows Undo only when `model_id` starts with "agent: " (tauriBridge.ts:979). An agent can therefore overwrite an existing Overview with no undo, which goes against ADR 0003 ("The user can undo the agent's changes"). | Failure scenario: the user made an Overview in the app with a paid cloud model, then an agent calls `save_summary` (prompt step 6, or a mistaken id). The old Overview is gone for good and the reply says `undo_available: false`. If an older `.prev` exists from an earlier agent transcription, the reply says `undo_available: true`, but Undo would roll back to that old snapshot and also drop the in-app summary and later edits. | Suggested fix: call `self.keep_undo(&t)?` in save_overview before saving, and make the Undo button depend on the `.prev` file existing, not on model_id alone. | Confidence: high

4. Severity: important | src-tauri/src/llm/llama.rs:267-283 (with lib.rs:282, 291-316) | Problem: `transcribe_asr` (Qwen3-ASR) restarts the single shared llama-server without taking `LOCAL_LLM_TURN`. Dictation AI processing and local summaries do take it. | Failure scenario: a live meeting is being transcribed with Qwen3-ASR and the user dictates with a local-LLM mode. `run_local_llm` restarts the server with the text model and kills the in-flight meeting piece, so that piece is "skipped" and its words never reach the transcript. The next meeting piece then restarts the ASR model under the dictation's chat call, so the dictation falls back to raw text. Several dictations in a row can hit the 3-fails limit and put "Nothing is being transcribed" on the meeting. A local summary running at the same time thrashes the same way. | Suggested fix: take `LOCAL_LLM_TURN` in transcribe_asr around start/wait and the request. | Confidence: medium

5. Severity: important | src-tauri/src/system/tts.rs:88-105 | Problem: read-aloud calls `clipboard.clear()` and then puts back only plain text (`get_text`). The paste path saves and restores every clipboard format (paste.rs:121-219, `win_clip`). | Failure scenario: the user has a screenshot, files, or rich text from Word/HTML on the clipboard, selects some text and presses the read-aloud hotkey. The image or files are gone, and rich text comes back as plain text. The file header (line 4) promises "clipboard preserved". | Suggested fix: reuse paste.rs's `win_clip::save/restore` (make it `pub(crate)`) in copy_selection on Windows. | Confidence: high

6. Severity: minor | src-tauri/src/transcripts.rs:206-213 (with mcp.rs:44, 309-317, 368-371) | Problem: deleting a meeting does not remove its WAV pieces in `transcripts/agent-pieces/`. Pieces are swept only when an MCP server starts, and only if they are over a day old. | Failure scenario: the user deletes a sensitive meeting that an agent transcribed. Up to five minutes of its audio per piece (a 1-hour, two-track meeting is ~24 files, ~230 MB) stays on disk indefinitely if no agent starts the server again. | Suggested fix: in `delete`, also remove `agent-pieces/{id}-*.wav`. | Confidence: high

7. Severity: minor | src-tauri/src/meeting_job.rs:117-120 | Problem: after `claim(id)` succeeds, the early returns via `?` on `transcripts::save(&t)` (line 118) and on `CAPTURE.lock()` (line 120) never call `release(id)`. The captures are dropped and the file is left as Running. | Failure scenario: the Others capture fails (so `t.error` is set) and the save then fails (disk full, or an antivirus lock on rename). Meeting start returns an error, and every later meeting or file transcription says "A file is being transcribed or a meeting recorded" until the app restarts. | Suggested fix: on those error paths, release the slot (and delete the entry) as the `started` error branch does. | Confidence: high

8. Severity: minor | src-tauri/src/system/tts.rs:112-160, 212-221 | Problem: `speaking` is set only in `spawn_playback`, after the copy thread has waited for modifiers (up to 400 ms) and run Ctrl+C (180 ms). Until then a second press does not count as "stop". | Failure scenario: the user double-taps the hotkey to start and then stop. Both presses run `copy_selection` at once. Thread 2 can read the cleared or already-copied clipboard as its "original" and restore it after thread 1 has put the user's text back, so the user's clipboard ends up holding the selected text. Both threads also synthesize into the same `tts.wav`. | Suggested fix: set `speaking` (or a "starting" flag) in read_selection before spawning the copy thread. | Confidence: medium

9. Severity: minor | src-tauri/src/llm/llama.rs:234-243 (and the fixed port at :13) | Problem: `wait_ready` checks `/health` before it checks whether our child process has exited, and the port is fixed at 8088. | Failure scenario: another local program already listens on 127.0.0.1:8088 and answers `/health` with 2xx. llama-server fails to bind and exits, but wait_ready returns Ok on its first poll. Dictation text and meeting summaries are then POSTed to that other program: local AI writing fails or behaves strangely and the text goes to a foreign process. This repeats on every call, because `is_running_model` then restarts the server. | Suggested fix: check `diag.exited` before the health check and treat an exited child as failure, or pick a free port per spawn. | Confidence: medium

10. Severity: minor | src-tauri/src/transcripts.rs:170-177 | Problem: `undo_agent_in` puts back the whole pre-agent snapshot, not just the agent's lines and summary. | Failure scenario: an agent transcribes a meeting, then the user renames it "Q3 planning", sets the People count, or makes an Overview in the app, and then clicks Undo to reject the agent's text. The rename, count and Overview are silently lost too. | Suggested fix: on undo, restore only lines, status, model_id, done_ms and summary from `.prev`, and keep the current name and others. | Confidence: medium

11. Severity: minor | src-tauri/src/meeting_job.rs:88 (with :126-127) | Problem: a live meeting sends raw f32 chunks from both tracks over an unbounded `channel()`. When speech-to-text is slower than real time, the queue grows without limit. | Failure scenario: a 2-hour meeting on a CPU-only laptop with a large Whisper model running at ~0.5x real time builds up about an hour of queue. That is roughly 460 MB of RAM (2 tracks × 64 KB/s), and after Stop the transcript needs about another hour to finish. The audio is already in the WAVs, so none of this queue needs to stay in memory. | Suggested fix: send i16 instead of f32, or bound the queue and re-read late audio from the WAV. | Confidence: medium

12. Severity: minor | src-tauri/src/meeting_job.rs:353-354 | Problem: `tell_speakers_apart` loads the whole Others track into a `Vec<f32>`. | Failure scenario: after a 3-hour meeting with speaker labelling on, the app briefly takes about 690 MB just for this buffer (more inside sherpa). On an 8 GB machine running a call app that can cause paging or memory pressure. Every People-count change (`meeting_set_people`) loads it again. | Suggested fix: keep the samples as i16 and convert per stretch, or process the track in windows. | Confidence: medium

13. Severity: minor | src-tauri/src/llm/openai.rs:41-44 | Problem: `ResponseMessage.content` is a plain `String`, so a response with `"content": null` fails to parse. | Failure scenario: a reasoning model through OpenRouter or another provider spends its whole output on reasoning and returns `content: null`. The summary or dictation fails with "invalid type: null, expected a string" instead of the clear "The model returned nothing." | Suggested fix: use `#[serde(default)] content: Option<String>` and treat None as empty. | Confidence: low

CLEAN:
- MCP id handling: every id is an `i64` used in `format!("{id}.json")`, so there is no path traversal. Piece files are always written under `transcripts/agent-pieces`. There are no shell or command calls.
- MCP input checks: speaker, person (1–50), time ranges (when the duration is known), and line, text and summary limits are all enforced. Running meetings are refused, and a refused save writes no undo copy.
- MCP logging: only the tool name, meeting id and errors are logged, never transcript text. stdout carries only protocol.
- API keys: none are logged anywhere in these files. `Cloud`'s Debug is never formatted.
- transcripts.rs save_in: temp file plus rename keeps single-writer saves atomic. mark_interrupted correctly restores a Transcribe-again that was cut short.
- transcribe_job: one job slot. Resume skip is sample-exact (tested). After 3 failures in a row the job fails; a single failure skips one piece. `finish` saves under the job lock.
- retranscribe: Cancel restores the snapshot, and the backup file covers a crash partway through.
- tell_speakers_apart, meeting_summarize, rename and delete all reload the file under `unless_running` before saving.
- meeting_summary: splitting and cutting never loses words and always moves forward (CJK too). Think-tags are stripped, and each meeting can only be summarized once at a time (`claim`).
- llama.rs: process watcher generations, stderr draining and kill/wait on stop are correct.
- openai.rs: STT retry and backoff are bounded. Error bodies are surfaced without the key.
- tts.rs: Piper gets its text on stdin, sherpa goes through FFI (hard rule 8), and stop/pause/resume use the channel correctly.
```

### Hotkey pipeline, paste, text formatting

```text
COVERAGE:
- src-tauri/src/system/hotkey.rs: 1432 lines, read fully: yes
- src-tauri/src/system/paste.rs: 236, read fully: yes
- src-tauri/src/system/foreground.rs: 180, read fully: yes
- src-tauri/src/system/overlay.rs: 353, read fully: yes
- src-tauri/src/system/textfmt.rs: 1357, read fully: yes
- src-tauri/src/system/soundalike.rs: 307, read fully: yes
- src-tauri/src/system/clipboard_file.rs: 161, read fully: yes
- src-tauri/src/system/secure_field.rs: 38, read fully: yes
- src-tauri/src/system/notice.rs: 89, read fully: yes
- src-tauri/src/system/tray.rs: 111, read fully: yes
- src-tauri/src/system/autostart.rs: 119, read fully: yes
- src-tauri/src/system/accessibility.rs: 30, read fully: yes
- src-tauri/src/system/job.rs: 224, read fully: yes
- src-tauri/src/system/paths.rs: 65, read fully: yes
- src-tauri/src/system/mod.rs: 48, read fully: yes
- src-tauri/src/history.rs: 170, read fully: yes
- src-tauri/src/logging.rs: 124, read fully: yes
- src-tauri/src/main.rs: 11, read fully: yes
(To confirm callers I also looked at: lib.rs 1035-1075, 1195-1324, 1740-1770; mcp.rs 30-63; transcription/server.rs 10-154; llm/llama.rs 14-27; inline_check.rs focused_field_text; src/stores/historyStore.ts; OverlayApp.tsx's pipeline://state listener. Cargo.toml has `panic = "abort"`, so any panic crashes the whole app.)

FINDINGS:

1. Important | src-tauri/src/system/hotkey.rs:738 (written), 1244-1257 and 1315 (read) | Problem: `target_hwnd` is one global, written when any recording is released. The window-changed guard reads it late, at paste time. A second dictation released while the first is still processing overwrites it, so the first dictation's guard compares against the wrong window. | Failure scenario: User dictates into Slack (window W1) and releases. Cloud STT or an AI mode takes a few seconds. Meanwhile the user switches to an email window (W2) and holds and releases the hotkey for a second dictation. finalize_recording stores W2 at line 738 before taking the PIPELINE lock. Dictation A then reaches line 1244 and sees target=W2, current=W2, so window_changed=false. A's Slack text pastes into the email, with no refocus and no "window changed" clipboard fallback. The comment at 772-774 confirms overlapping dictations are expected. `active_app` (line 344, read at 986) has the same per-dictation-vs-global problem for per-app profiles. | Suggested fix: Capture hwnd and active app per dictation (pass them into process_audio_pipeline with the samples) instead of reading shared AppState fields at paste time. | Confidence: high

2. Important | src-tauri/src/system/job.rs:188-192 | Problem: On Unix, reap_orphans looks for `<exe dir>/whisper-server` and `<exe dir>/llama/llama-server`, but the sidecars launch from `paths::bundled_dir()` (server.rs:14-16, llama.rs:16-26). That is Contents/Resources on macOS and usr/lib/Silent Voice on Linux. `adopt()` does nothing on Unix, so reaping is the only cleanup there, and it never matches an installed build. | Failure scenario: The app crashes on Mac or Linux (any panic aborts because of panic=abort). whisper-server keeps running on port 8090 with the old model, holding RAM/VRAM. On next launch, the new whisper-server fails to bind. wait_ready (server.rs:133-146) accepts any HTTP reply, so it talks to the orphan. Dictations then use the orphan's stale model, language and prompt. Switching models in the UI has no effect until the user kills the process by hand. | Suggested fix: Build the reap paths from `paths::bundled_dir()`, the same way server.rs/llama.rs do. | Confidence: medium-high

3. Important | src-tauri/src/system/textfmt.rs:668-699 (local_ok at 680) | Problem: join_emails turns any "<word> at <domain.tld>" into an email address, and the preceding word only needs to be alphanumeric. | Failure scenario: "Sign up at github.com" pastes as "Sign up@github.com". "I work at Amazon dot com" becomes "I work@amazon.com", because the "dot com" join runs first and then join_emails fires. "Find it at example.com" becomes "Find it@example.com". These are common dictations, and the text is also lowercased. | Suggested fix: Require an explicit spoken cue ("at sign", or a local part spoken with dot/underscore pieces), or skip common words before "at" (prepositions, pronouns, verbs). | Confidence: high

4. Important | src-tauri/src/system/paste.rs:171-176 together with 109-111 | Problem: When the clipboard snapshot passes 64 MB it is thrown away (`out.clear()`), so nothing is restored and the user's clipboard is replaced by the dictation. Windows also lists synthesized duplicates (CF_DIB plus CF_DIBV5 for one bitmap), and save() renders and counts each one. | Failure scenario: The user presses PrintScreen on a 4K monitor (3840x2160x4 is about 33 MB per DIB format; CF_DIB plus CF_DIBV5 is about 66 MB), then dictates. The screenshot is gone and Ctrl+V gives the dictated text. A large Excel range copy also forces Excel to render every delayed format on each dictation, which is slow and can exceed the same limit. | Suggested fix: Skip synthesized formats (keep only CF_DIBV5 or CF_DIB, and one text format) so Windows can re-synthesize the rest, and raise or remove the hard discard. | Confidence: medium

5. Minor | src-tauri/src/system/textfmt.rs:209-223, 76-146, 298 | Problem: format_numbers builds its word list from punctuation-stripped cores, so parse_int/parse_year merge number words across commas and sentence ends, and the punctuation in between is dropped. | Failure scenario: "She turned twenty. Five years later she moved." pastes as "She turned 25 years later she moved." "It was ninety. Nine of us stayed" becomes "It was 99 of us stayed". | Suggested fix: Stop a number parse at any token whose `trail` is non-empty (only the last consumed token may carry punctuation). | Confidence: high

6. Minor | src-tauri/src/system/textfmt.rs:549-551, 580-582 | Problem: "underscore" and "at sign" always glue to the neighbouring words, including in ordinary prose. | Failure scenario: "I want to underscore the importance" becomes "I want to_the importance". "learning to look at sign language" becomes "learning to look@language". | Suggested fix: Apply the STANDALONE_BEFORE-style guard to these too, or require a non-dictionary or code-like neighbour before joining. | Confidence: high

7. Minor | src-tauri/src/system/autostart.rs:98-105 | Problem: The Linux autostart entry writes `current_exe()`. For an AppImage that is the temporary /tmp/.mount_XXXX path, which changes every launch. lib.rs:1051-1053 already handles `$APPIMAGE` for the MCP path, but autostart does not. Exec= is also unquoted. | Failure scenario: An AppImage user turns on "Launch at startup". After a reboot, the .desktop entry points to a mount path that no longer exists, so the app never starts. The toggle still shows enabled, because is_enabled only checks that the file exists. | Suggested fix: Use `$APPIMAGE` when set, and quote the Exec path. | Confidence: high

8. Minor | src-tauri/src/system/hotkey.rs:248-251, 1393-1399 with overlay.rs:314-333 | Problem: When a pipeline finishes it always emits "done" and then "idle" and schedules auto-hide, even if a newer recording is already live. OverlayApp sets its state straight from these events. | Failure scenario: Dictation A is processing and the user starts recording B. When A finishes, the pill flips to done, then idle, while the mic is still recording B. With "hide pill when idle" on, the pill disappears 5 s later in the middle of B's recording. | Suggested fix: In go_idle and the done beat, skip the state emit and autohide when `state.recorder` is Some. | Confidence: high

9. Minor | src-tauri/src/history.rs:31-37, 82-84, 89-93 | Problem: load() turns any parse error into an empty list, and append() then saves [new entry], so an unparseable history.json is overwritten without a backup. Every save() also writes the same fixed `history.json.tmp`, so two overlapping saves can rename a half-written tmp. | Failure scenario: The frontend `save_history` (for example a delete in History) runs while the pipeline's append() is saving. Writer B truncates the tmp while A renames it, and history.json ends up as truncated JSON. The next dictation's load() returns [] and append() writes a 1-entry file, which silently erases all prior history. A file damaged by a crash is replaced the same way. | Suggested fix: On a parse error, rename the file to history.json.bad before writing anything, and serialize save() with a process-wide mutex (or use a unique tmp name). | Confidence: medium

10. Minor | src-tauri/src/system/paste.rs:78-79 | Problem: On Wayland, the text is typed with `wtype -- text`. wtype sends '\n' as a Return keypress, while the clipboard path pastes it as literal newlines. | Failure scenario: On Hyprland or Sway, a user dictates "shopping bullet point milk bullet point eggs" into Discord or Slack. structure_text inserts "\n- ", and each newline is typed as Enter, so the list goes out as three separate messages. | Suggested fix: Type newlines as Shift+Return (or split the text and send `-k`/modifier sequences), or prefer wl-copy plus Ctrl+V when the text has newlines. | Confidence: medium

11. Minor | src-tauri/src/system/hotkey.rs:166-175 | Problem: After a replacement trigger, all following `. , ! ? ; :` characters are swallowed, even mid-sentence and on questions. | Failure scenario: With the snippet "my address" set to "12 Main St", dictating "Can you ship it to my address?" pastes "Can you ship it to 12 Main St" (question mark lost). "Send it to my email, then call me" loses the comma. | Suggested fix: Only swallow punctuation when the trigger ends the whole utterance (nothing but whitespace after it). | Confidence: high

12. Minor | src-tauri/src/system/textfmt.rs:929-949 | Problem: The pronoun-I rule treats the "i" in "i.e." as the pronoun, because '.' ends the word scan. The following '.'+space then capitalizes the next word. | Failure scenario: "use i.e. this one" pastes as "Use I.e. This one". | Suggested fix: Skip the pronoun rule when the matched "i" is directly followed by '.' and another letter. | Confidence: high

13. Minor | src-tauri/src/system/textfmt.rs:773-775 | Problem: A bare "bullet" (and "number one" to "number ten") anywhere in the text becomes a list break. The HANDBOOK says nothing about this. | Failure scenario: "we had to bite the bullet" pastes as "We had to bite the\n-". "he's my number one fan" becomes "He's my\n1. Fan". | Suggested fix: Drop bare "bullet" (keep "bullet point"), or only act on these at the start of the utterance or after a pause or punctuation. | Confidence: medium (may be an intended trade-off)

14. Minor | src-tauri/src/system/hotkey.rs:344-348 | Problem: `active_app` is only overwritten when foreground_app() returns Some. When detection fails, the previous dictation's app stays and its per-app profile is applied. | Failure scenario: macOS without Automation permission for System Events (osascript fails), or Windows with a protected process in front: the user dictates into VS Code (profile "Code mode"), then into a window where detection fails. The second dictation is still rewritten with VS Code's AI-mode prompt. | Suggested fix: Clear active_app when foreground_app() returns None. | Confidence: medium

CLEAN:
- hotkey tap/double-tap/lock state machine, the press_seq supersede logic, and spurious-release filtering: consistent.
- grab_escape on/off ordering (latest wish wins, off the hotkey thread): fine.
- Transcription watchdog and the PIPELINE serialization of last.wav: fine.
- tidy_ai_output char-indexed quote stripping, paste_verdict, corrected_phrases slicing and bounds: no panics found.
- paste.rs press_shortcut always releases the modifier; restore only when the clipboard is still ours; restore frees memory only on SetClipboardData failure. Fine.
- foreground.rs refocus (AttachThreadInput attach/detach paired) and exe-name lookup: fine.
- clipboard_file.rs HGLOBAL ownership (freed only when not accepted); callers in lib.rs reject '/', '\\', '..' in the file name (no path traversal).
- secure_field.rs fails open on its own thread; notice.rs main-thread dispatch; tray.rs record toggle bypasses the tap machine (hard rule 10) and red-dot pixel bounds are fine.
- overlay.rs: opaque, shadow off, fixed size (hard rules respected); saved-position restore and z-order re-raise look correct.
- soundalike.rs: letter/digit indexing is guarded, u32 parse overflow falls back without panic, and run/phrase matching bounds are fine.
- job.rs Windows: canonical-path match before TerminateProcess, and the job object uses KILL_ON_JOB_CLOSE. Fine.
- paths.rs, accessibility.rs, mod.rs, main.rs (--mcp exits via process::exit and never falls through to run()): fine.
- logging.rs: newline-stripped lines, size rotation, no dictated text logged from this section (the paste log line records only counts and handles); export/reveal quoting is fine.
- history.rs clip deletion keeps clips newer than the newest surviving entry, as its comment intends.
```

### lib.rs commands, downloads, models

```text
COVERAGE:
- src-tauri/src/lib.rs: 2029 lines, read fully: yes
- src-tauri/src/models/mod.rs: 3 lines, read fully: yes
- src-tauri/src/models/registry.rs: 358 lines, read fully: yes
- src-tauri/src/models/downloader.rs: 1016 lines, read fully: yes
- src-tauri/src/models/hf.rs: 548 lines, read fully: yes
- src-tauri/src/system/hardware.rs: 328 lines, read fully: yes
- src-tauri/tauri.conf.json: 57 lines, read fully: yes
- src-tauri/capabilities/default.json: 30 lines, read fully: yes (it is the only file in capabilities/)
- src-tauri/Cargo.toml: 110 lines, read fully: yes
Other files opened only to confirm callers: transcription/whisper.rs (1-130), system/sherpa_stt.rs (420-480), llm/llama.rs (80-150), transcripts.rs (search/list/audio_clip), src/stores/modelStore.ts, src/components/dashboard/hf/HfBrowser.tsx (getModelId and doDownload), src/services/catalog.ts (qwen3-asr entry).

FINDINGS:

1. Severity: important | src-tauri/src/models/downloader.rs:602-605, 679-690 (lock held at lib.rs:247-252) | Problem: The download client has no connect or read timeout, and the pause/cancel flag is checked only when a chunk arrives (`while let Some(chunk) = stream.next().await`). A stalled connection blocks forever while holding the per-model tokio mutex. | Failure scenario: The laptop sleeps or Wi-Fi drops mid-download and the TCP connection goes half-open. Progress freezes. Pause and Cancel do nothing (cancel_download sees an "active" flag, so it neither cleans up nor emits). Clicking Download again hangs in `register_download` → `lock_owned().await` forever. Only restarting the app fixes it. | Suggested fix: Set `read_timeout`/`connect_timeout` on the client, and `tokio::select!` between `stream.next()` and a stop notification (for example a `tokio::sync::Notify` in DownloadStopFlag). | Confidence: high

2. Severity: important | src-tauri/src/lib.rs:640-648 | Problem: `set_hotkey` unregisters the old dictation hotkey before it parses and registers the new one, and never rolls back on failure. `set_paste_last_hotkey` (668-677) and `set_tts` both do roll back. | Failure scenario: The user picks a combo another app already owns (register fails with "already registered") or one the parser rejects. The command returns an error, but the old hotkey is already unregistered, and config.hotkey still names it. Dictation by hotkey is dead until restart, while the UI still shows the old key. | Suggested fix: Parse first. Then register the new key, re-register `prev` if that fails, and only unregister `prev` after the new one succeeds (skip the swap when they are equal). | Confidence: high

3. Severity: important | src-tauri/src/lib.rs:1821-1832 | Problem: The 30 s keep-warm tick runs `engine.transcribe(&[0.0; 1600])` on the shared sherpa recognizer without taking `stt_gate`. AppState's own comment (239-242) says concurrent decodes on that engine garble or truncate output. The only guard is `state.recorder.is_some()`. | Failure scenario: Right after hotkey release the recorder is taken (None) while the final decode runs under the gate. During Transcribe-a-file and meeting transcription the recorder is None the whole time. Each tick that lands then decodes concurrently on the same recognizer. With a Parakeet/Moonshine/SenseVoice model a long meeting gets about 120 overlapping decodes per hour, giving garbled or truncated pieces. | Suggested fix: Use `stt_gate.try_lock()` in the tick and skip the warm decode when the gate is busy. | Confidence: medium (relies on the code's own claim about concurrent decode)

4. Severity: important | src-tauri/src/models/downloader.rs:618-622, 656-673, 729-742 | Problem: Resume trusts any existing `<dest>.part` regardless of which URL produced it. There is no ETag or If-Range, and the size check only compares against `resume_from + content_length`, so a mixed file passes. | Failure scenario: In the HF browser the model id is the lowercased basename (HfBrowser.tsx:1142-1150). whisper.cpp's converter names its output `ggml-model.bin` by default, and llama.cpp quantize uses `ggml-model-q4_k_m.gguf`, so many repos share a name. The user pauses repo A's `ggml-model.bin`, then downloads repo B's. fetch_to_file sends `Range: bytes=<A's length>-` to B, gets a 206, and appends B's tail to A's head. The length check passes and the file is renamed into place as "downloaded". whisper/llama then fails to load it or produces garbage. | Suggested fix: Write the URL and ETag next to the `.part` (or send If-Range with the stored ETag), and restart from zero when they don't match. | Confidence: medium

5. Severity: important (security; needs a malicious or compromised archive) | src-tauri/src/models/downloader.rs:238-249 | Problem: The zip-slip guard checks only the entry's own path. Then `entry.unpack(&target_path)` (not `unpack_in`) creates symlink and hard-link entries with an unvalidated `link_name`, and later entries are written through them. | Failure scenario (macOS/Linux): a tampered `.tar.bz2` contains the symlink `x -> ~/Library/LaunchAgents` followed by the file `x/evil.plist`. `rel_is_safe("x/evil.plist")` passes, `create_dir_all(parent)` follows the link, and the file lands outside the models dir. The archive URLs come from the page (`download_stt_archive(url)`), from k2-fsa release assets, or from `download_tts_model`. | Suggested fix: Skip entries whose `entry_type()` is a symlink or hard link (or use `entry.unpack_in(&dest)`, which validates link targets). | Confidence: high (mechanism)

6. Severity: important (perf) | src-tauri/src/lib.rs:342-344, 1082-1084, 1088-1090, 1093-1095, 1098-1100, 1067-1078 | Problem: These are sync (non-async) Tauri commands, so they run on the main thread. `copy_diagnostics` calls `hardware::detect()`: `System::new_all()` followed by a redundant `refresh_all()`, DXGI enumeration, and on macOS spawning `system_profiler`, which takes seconds. `transcripts_list` and `meetings_search` parse every transcript JSON with all its lines. `meeting_audio_clip` decodes up to 10 min per track. | Failure scenario: A user with many hour-long meetings types in the Notetaker search. Each call parses every transcript on the main thread, so the window stutters and the event loop stalls for every window, overlay pill included. On macOS, Copy diagnostics freezes the app for 1-3 s. | Suggested fix: Make these `async` (or `#[tauri::command(async)]`) and push the work into `spawn_blocking`. Drop the extra `refresh_all()` in `detect()`. | Confidence: high (mechanism), medium (how bad it gets)

7. Severity: minor | src-tauri/src/models/downloader.rs:95-101 (and delete_model 750-763 for qwen3-asr) | Problem: Deleting a model never stops the llama-server that may have it loaded. llama-server memory-maps the GGUF (no `--no-mmap` at llm/llama.rs:108-124), and nothing ever stops it after use. | Failure scenario (Windows): After a dictation in a "local" AI mode, the user deletes that LLM in the Model Store. `remove_file` fails with "being used by another process" and the multi-GB file stays. For a loaded Qwen3-ASR, `remove_dir_all` can delete some files and fail on the mapped one, leaving a half-deleted model that no longer lists as installed but still holds GBs. | Suggested fix: If `state.llama.is_running_model(id)` (or the ASR model is loaded), stop the server before deleting. | Confidence: medium

8. Severity: minor | src-tauri/src/models/downloader.rs:418-427 | Problem: Switching GECToR variant deletes the installed variant before the new download starts. | Failure scenario: The user has int8 working and picks fp32 (about 500 MB), then cancels, pauses, or loses the network. `gector_installed()` is now false, and the grammar pass silently stops until a download completes. | Suggested fix: Download the new variant first, then delete the other one after success. | Confidence: high

9. Severity: minor | src-tauri/src/models/downloader.rs:257, 280-281 | Problem: `extract_tar_bz2` deletes the archive even when extraction failed. `download_stt_archive` extracts straight into the final model dir without clearing it first. Presence-only checks (`registry.rs:177-197`) can't tell a truncated file from a good one. | Failure scenario: The disk fills while a ~600 MB Parakeet archive is extracting. The user gets an error, the downloaded archive is gone (a retry re-downloads everything), and the partly written files stay in `models/<id>/`. If the truncated file is not the last one the check looks for, the model lists as downloaded and then fails with "files may be corrupted". | Suggested fix: Extract into a temp sibling dir, rename on success, and keep the archive when extraction fails. | Confidence: medium

10. Severity: minor | src-tauri/src/models/downloader.rs:394-402 (also 436-447) | Problem: CoEdIT and GECToR call `download_to` for every file without skipping ones already complete, unlike vad/diarize/llama-asr (`!dest.exists() &&`). There is no resume command, so resuming re-invokes the whole download. | Failure scenario: The user pauses CoEdIT while the decoder downloads, then resumes. The encoder (hundreds of MB) is fetched again from zero before the decoder resumes, and progress jumps back to 0. | Suggested fix: Skip files whose final dest already exists, as the other multi-file downloads do. | Confidence: high

11. Severity: minor | src-tauri/src/models/downloader.rs:463-478 | Problem: Cancelling a paused download only removes `.part` files in a fixed set of locations, which misses `models/<id>/<name>.gguf.part` (Qwen3-ASR) and the `speakers` dir. | Failure scenario: The user pauses Qwen3-ASR 1.7B at 1.5 GB, then clicks Cancel. The UI says cancelled, but the 1.5 GB `.part` stays on disk indefinitely. | Suggested fix: Also scan `stt_model_dir(id)` and `diarize_dir()` (for "speakers") for `*.part`. | Confidence: high

12. Severity: minor | src-tauri/src/models/downloader.rs:69-79 with registry.rs:267-269 | Problem: `download_model` saves `file_name` verbatim and never checks it against `model_id`. The HF browser lowercases the id but keeps the filename's case, and `list_downloaded` returns the case-preserved id. | Failure scenario: An HF STT file named `ggml-Distil-Large-V3-Q5_K.bin` downloads under id `distil-large-v3-q5_k`. After restart, `list_downloaded` reports `Distil-Large-V3-Q5_K`, so the store shows it as not downloaded. On Linux, `model_path(id)` can't find the file. | Suggested fix: Have the backend save as `registry::model_file_name(&model_id)` (or reject a file_name that differs). | Confidence: medium

13. Severity: minor | src-tauri/src/system/hardware.rs:83-90 | Problem: `free_disk_gb` is the largest free space across all disks, not the free space on the data drive (the comment says otherwise). | Failure scenario: C: has 3 GB free and D: has 400 GB. Home and diagnostics show "400 GB" free, so the user downloads a 4 GB model into %APPDATA% on C:, and it fails with disk full. | Suggested fix: Pick the disk whose mount point is the longest prefix of `registry::models_dir()`. | Confidence: high

CLEAN:
- safe_id on model/voice ids and file names in every download/delete path that joins a page string into a path; llama-asr file names derived from URLs are also checked
- Tar `..`/absolute/drive-prefix entries are rejected by `rel_is_safe` (only links are missing, see 5)
- Resume logic: a 200 reply to a Range request truncates and restarts, 416 drops a stale part, and a length mismatch retries before failing; `.part` is renamed only when complete
- Per-model download lock and the DownloadGuard drop order (map entry removed before the lock is released)
- read_audio_clip / copy_audio_file / retranscribe_clip reject separators and `..`
- transcript_export picks the save path in Rust (the page can't choose it)
- hf.rs: repo id validated before going into the URL path, search query URL-encoded, 15 s timeout, README truncated on a char boundary
- CSP: script-src 'self', no remote connect-src (all network goes through Rust), withGlobalTauri false
- Capabilities: shell execute/spawn are granted but unused by the frontend and have no scope, so they're inert; updater/process/dialog/store match actual use
- Updater pubkey/endpoint, and the release profile settings (panic=abort means mutexes never poison in release)
- Exit handler stops llama-server and whisper-server; single-instance registered first; close hides to tray
- STT engine routing and installed checks in registry.rs; the qwen3-asr catalog mmproj filename starts with "mmproj", matching `llama_asr_paths`
- No API keys in diagnostics_header or in this section's log lines
```

### Settings pages, HF browser, providers

```text
COVERAGE:
- src/components/dashboard/settings/catalog.tsx: 894 lines, read fully: yes
- src/components/dashboard/settings/downloads.tsx: 161, read fully: yes
- src/components/dashboard/settings/icons.tsx: 91, read fully: yes
- src/components/dashboard/settings/parts.tsx: 612, read fully: yes
- src/components/dashboard/settings/search.test.ts: 63, read fully: yes
- src/components/dashboard/settings/topics.tsx: 26, read fully: yes
- src/components/dashboard/hf/HfBrowser.tsx: 1379, read fully: yes
- src/components/dashboard/hf/SimpleMarkdown.tsx: 86, read fully: yes
- src/components/dashboard/hf/SimpleMarkdown.test.ts: 86, read fully: yes
- src/components/dashboard/hf/fit.tsx: 242, read fully: yes
- src/components/dashboard/providers/ProviderCards.tsx: 289, read fully: yes
- src/components/dashboard/providers/shared.tsx: 552, read fully: yes
To confirm call paths I also read: stores/modelStore.ts, stores/settingsStore.ts, hooks/useRuntimeSync.ts, dashboard/ApiKeys.tsx, dashboard/ModelStore.tsx (lines 195-230), parts of services/tauriBridge.ts and services/updater.ts, and on the Rust side downloader.rs (safe_id, download/delete), registry.rs (list_downloaded*), lib.rs (delete/cancel/update_runtime_config/ensure_local_llm) and llm/llama.rs (start/stop).

FINDINGS:

1. Severity: important | src/components/dashboard/hf/HfBrowser.tsx:741, 776-779, 942, 989-991, 1335 (plus stores/modelStore.ts:165-174, 232-242) | Problem: Remove is offered for a model that is in use and gives no warning. The store's remove/removeLlm have no catch, and the callers don't await them, so a failed delete is an unhandled rejection. HfDetail's Remove (1335) deletes on one click with no confirm dialog. | Failure scenario: (a) A user's local LLM is assigned to a mode. llama-server stays running with that model after use (lib.rs:290 "unless it already runs it"), and it starts without --no-mmap (llama.rs:108-124), so Windows keeps the .gguf locked. The user clicks Remove and confirms. delete_llm_model fails with a sharing violation, the dialog closes, the row still says Downloaded, and no error appears anywhere. (b) The user removes the active STT model: the confirm dialog only says "You can download it again later", active_stt_model still points at the deleted file, and dictation is broken until they pick another model. (c) In the HF "Choose version" panel, one stray click on Remove deletes a multi-GB file at once. | Suggested fix: Await remove in try/catch and show the error. Warn in the dialog, or block, when the model is in use (stop llama-server before deleting an LLM). Put HfDetail's Remove behind the same ConfirmDialog. | Confidence: high (a: medium-high, it depends on the Windows file lock)

2. Severity: important | dashboard/ApiKeys.tsx:30 → stores/settingsStore.ts:246-247; providers/shared.tsx:124-126; hooks/useRuntimeSync.ts:137 | Problem: Removing a cloud provider, or turning off its "Speech-to-text" use, leaves settings.stt_cloud_provider_id pointing at it. When no local model is set, useRuntimeSync returns early (`if (!model && !sttProvider) return;`), so the backend keeps its old "cloud" config, including base URL and API key. | Failure scenario: A user dictates through OpenAI cloud STT with no local model downloaded. They remove the OpenAI provider, and the dialog says it "deletes ... and its saved API key". Dictation keeps sending audio to OpenAI with the deleted key until the app restarts. If they do have a local model, the backend switches to it, but the stale id is still truthy. HfBrowser.tsx:223/603 then treats STT as cloud, so no voice model shows "In use" and the active one offers "Select". | Suggested fix: In deleteProvider, and when toggleUse removes "stt", clear stt_cloud_provider_id if it matches. Always push the local/cloud source to the backend, even when the model is empty. | Confidence: high for the UI desync, medium for the backend path (it needs the no-local-model case)

3. Severity: important | hf/HfBrowser.tsx:1142-1151, 1167, 1211; stores/modelStore.ts:212-215 | Problem: A custom HF LLM's id is just its lowercased filename stem, so the same filename in two repos maps to the same id and the same `<id>.gguf` file. | Failure scenario: The user downloads `ggml-model-Q4_K_M.gguf` from repo A, then opens repo B, which has a file with the same name. B's row shows "Downloaded / Assign to a mode", so B can never be downloaded. Assigning it actually runs A's model, and customLlm keeps A's metadata (`exists ? s.customLlm`). Removing it from B's row deletes A. | Suggested fix: Build the id from repo plus file (e.g. a sanitized `owner--repo--file`) so it stays unique and passes safe_id. | Confidence: medium (it depends on how common shared filenames are)

4. Severity: minor | providers/shared.tsx:64-69, 99, 444 | Problem: The test result in `tests[p.id]` is never cleared when the key, base URL or model changes, and statusOf uses it as-is. | Failure scenario: The provider tested green ("Connected"). The user pastes a different, wrong key. The badge still says Connected, and the first real dictation silently falls back to raw text. | Suggested fix: Clear `tests[p.id]` whenever api_key, base_url, model or stt_model is updated. | Confidence: high

5. Severity: minor | providers/shared.tsx:95-98, 243-246 | Problem: The model list and error are cached per provider id and never cleared when the key or base URL changes. The auto-load effect only runs when there is no list and no error. | Failure scenario: Opening the picker with a bad key shows "401". The user fixes the key and reopens: the 401 is still there until they find the small reload icon. Likewise, after changing a Custom base URL, the old server's models are still listed and can be picked. | Suggested fix: Drop models/info/modelError for a provider when its api_key or base_url changes. | Confidence: high

6. Severity: minor | hf/fit.tsx:89-117 with hf/HfBrowser.tsx:1126, 1358 | Problem: FitCheckDialog's focus effect depends on `onCancel`, which callers pass as a new inline arrow on every render. HfDetail subscribes to the whole `progress` map, so every progress tick of any download re-renders it, and the dialog re-runs focus each time. | Failure scenario: Another model is downloading. The user opens a "may run slowly" check for an HF file and tabs to Cancel. The next progress event moves focus back to "Download anyway", and pressing Enter starts a multi-GB download they meant to cancel. | Suggested fix: Run the focus effect only when `check` changes (keep onCancel in a ref), or memoize onCancel and subscribe to `progress[mId]` only. | Confidence: medium

7. Severity: minor | hf/HfBrowser.tsx:1148 vs 1223; src-tauri/src/models/registry.rs:267-269 | Problem: The custom STT id is lowercased, but the file is saved under its original case, and list_downloaded returns the real case. | Failure scenario: The user downloads `ggml-Foo-Q5_0.bin` and selects it. After a restart, the downloaded set holds "Foo-Q5_0" while active_stt_model is "foo-q5_0". The panel shows Download again, the model is not marked In use, and findSttModel lookups miss it. | Suggested fix: Keep the filename's case in the id, or lowercase both sides when comparing ids. | Confidence: medium

8. Severity: minor | hf/HfBrowser.tsx:226-230, 1029-1038 | Problem: HF rows decide "downloaded / in use" by checking whether a downloaded file stem contains the repo name. GGUF repos are named "...-GGUF" and their files are not, so this almost never matches. Very short repo names can also match unrelated files. | Failure scenario: The user downloads Q4_K_M from `bartowski/Llama-3.2-3B-Instruct-GGUF` and assigns it to a mode. The trending/search row never shows "In use" and doesn't sort to the top. | Suggested fix: Record the source repo id with each custom download (customLlm already stores the URL) and match on that. | Confidence: high

9. Severity: minor | settings/downloads.tsx:130, 155-157 | Problem: The GECToR variant is local component state and resets to "int8" on remount, but Resume calls downloadGectorModel(variant) with whatever the state currently is. | Failure scenario: The user starts "Best quality" (512 MB), pauses, leaves Settings and comes back, then clicks Resume. Balanced downloads instead, and the fp32 .part files stay orphaned on disk. | Suggested fix: Remember the variant in progress or settings, or ask the backend which variant's .part exists, and resume that one. | Confidence: medium

10. Severity: minor | settings/downloads.tsx:36-43, 108-113, 135-139; settings/catalog.tsx:634-640, 783-786 | Problem: The async click handlers have try/finally but no catch: DownloadButton.run, CoEdIT/GECToR Remove, PlaySample's ttsSpeakText, and AgentConnect's copy. | Failure scenario: Offline, the user clicks "Download · 818 MB". The bar flashes, then the button goes back to Download with no message. Play on a voice whose files are gone does nothing. In both cases the console gets an unhandled rejection. | Suggested fix: Catch and show the error inline, as CopyDiagnostics already does. | Confidence: medium

11. Severity: minor | settings/catalog.tsx:332-334; settings/parts.tsx:353-361 | Problem: "Suggest clearer wording" is visible only with `inline_proofread && coeditReady`, but its `requires` is "coedit", whose row is always visible. | Failure scenario: CoEdIT is downloaded and underlines are off. Searching "clearer" says: Turn on "Fix grammar before pasting". Clicking it jumps to the CoEdIT row, and turning that on never reveals the setting, because underlines are what's missing. | Suggested fix: Give the "coedit" def a visible/requires chain that includes proofread, or point rewrites' requires at "proofread" when coeditReady is true. | Confidence: high

12. Severity: minor | hf/HfBrowser.tsx:37-39 | Problem: `Math.ceil` on the day difference means "Today" only shows for a 0 ms difference. | Failure scenario: A model updated 2 hours ago shows "1 day ago". | Suggested fix: Use Math.floor. | Confidence: high

CLEAN:
- SimpleMarkdown XSS: it escapes `& < >` before any transform, never builds an attribute from README text, and strips images and links. The parse5 tests cover the known payloads.
- Remote URLs: nothing opens links from HF data. ProviderLogo fetches no remote images. HF repo and file ids only reach Rust downloads, where safe_id rejects separators, `..` and drive prefixes.
- HF search: debounced 400 ms. The search and details effects both ignore stale responses. Offline shows a clear "unreachable" message.
- Download pause/resume/cancel in SttRow/LlmRow/HfDetail: states are consistent, and cancel on a paused download is cleaned up by the backend (clean_part_and_emit_cancelled).
- API keys: the input is a password field with autocomplete off. Keys are not logged and not included in copy_diagnostics/export_logs. On desktop they live in settings.json via tauri-plugin-store, not localStorage (plaintext on disk; the browser-dev fallback is localStorage).
- Settings persistence and backend sync: every control writes through setSettings. useRuntimeSync debounces setBehavior, and update_runtime_config debounces model rebuilds, so typing and slider drags don't storm IPC.
- Settings search, jump targets (apart from #11), Info popover, Collapse and useJump: listeners and timers are all cleaned up.
- Fit grouping and the FitCheck memory maths: no divide-by-zero, and the hardware-null paths fall back to "good".
- Provider presets, add/toggle-use and the STT/LLM test split: correct, apart from #4 and #5.
```

### Inline checker (Windows)

```text
COVERAGE:
- src-tauri/src/system/inline_check.rs: 1957 lines, read fully: yes
- src-tauri/src/system/squiggle.rs: 1463 lines, read fully: yes
- src-tauri/src/system/squiggle_overlay.rs: 211 lines, read fully: yes (macOS/Linux only; nothing Windows-relevant to report)
- src-tauri/src/system/inline_types.rs: 235 lines, read fully: yes
- src-tauri/src/system/inline_rules.json: 225 lines, read fully: yes
- src-tauri/src/system/lint_worker.rs: 420 lines, read fully: yes
- src-tauri/src/system/win_events.rs: 173 lines, read fully: yes
- src-tauri/src/system/chromium_a11y.rs: 189 lines, read fully: yes
- src-tauri/src/system/fix_input.rs: 110 lines, read fully: yes
Also read, to confirm callers: CLAUDE.md, docs/grammar-vs-grammarly.md, HANDBOOK inline-proofreading section (lines 685-849), proofread.rs:160-363 (suggestion shapes), hotkey.rs:780-849 (focused_field_text callers).

FINDINGS:

1. Severity: important | inline_check.rs:1282 + 1303-1318 (wait_landed), with fix_input.rs:73-79 and inline_check.rs:480-500 | Problem: `wait_landed` checks only that the text starts with `before + replacement`. For any fix whose replacement is a prefix of the flagged text, that is already true before the keys land. This covers every removal (Filler suggestion `""`, proofread.rs:356; Harper `Remove`) and every Repetition fix ("the the" -> "the", proofread.rs:289). So it returns at once and the Fix all guard against queued keys does nothing for deletions. Both kinds count as Grammar, so `fixable` includes them. | Failure scenario: In Notepad, the user types "So um I think uh we should go." and presses Fix all 2. The "uh " fix runs first: it queues Delete, and `wait_landed` passes at 0 ms. The "um " fix then selects "um ". The queued Delete removes that selection, and the second Delete, now with nothing selected, deletes the "I". The result is "So think uh we should go." The log says "fix all: 2 of 2 applied". This is the same SendInput ordering race the doc saw with typed text ("teh" -> "tihe"). | Suggested fix: Make `wait_landed` also require the original text after the span (for example `chars[end..]`, or a few chars of it plus the expected new length) right after the replacement, so a removal is only "landed" once the old characters are gone. | Confidence: medium-high

2. Severity: important | squiggle.rs:310-324 (card_key_hook), 1011, 1123, 1177-1182 | Problem: While a keyboard card (Alt+Shift+G) is open, the hook swallows D, F, 1-3, numpad 1-3, Enter and Esc system-wide, and also Shift+those keys. The card stays open for 20 s whatever the user does. Typing after the flagged issue leaves its SquiggleInfo unchanged, so `popup_still_valid` keeps the card up, and `inside` is forced true by KEYBOARD. | Failure scenario: The user presses Alt+Shift+G, looks at the card, and goes back to typing at the end of the text: "I need to fix this". The "f" is eaten and runs Fix all on every visible grammar issue; or the "d" is eaten and dismisses the issue. The letters are missing from the text. Pressing Enter to send a chat message instead applies suggestion 1, and the message is not sent. The same happens if they alt-tab to another app within 20 s. Side cost: the hook thread pumps every 15 ms, so every keystroke on the PC can be delayed by up to 15 ms while the card is open. | Suggested fix: Close the keyboard card (and drop the hook) on any key that is not a card key, on a text change or caret move in the field, or when the foreground window changes. Also skip keys marked LLKHF_INJECTED. | Confidence: high

3. Severity: important | inline_check.rs:1264 with range_for 1439-1473 (check at 1469-1471) | Problem: For a pure insertion ("a" -> "an", Harper InsertAfter, GECToR $APPEND), `smallest_edit` returns from == to, so `range_for` checks an empty range. Its read-back test compares "" with "" and always passes, so the first candidate (the CRLF-collapsed offset) is used unchecked. The Step 6 change thus lost the "verify by reading back" guard (HANDBOOK, "do not regress") for insertions. | Failure scenario: Line 3 of a field whose provider returns "\r\n" and moves over it as two units: the user clicks "an" for "a apple". The caret goes 2 chars too early and "n" is typed into the wrong word. The same happens after any offset drift from emoji (finding 4): "👍🏽 I ate a apple" in a Chromium app becomes "a napple". `wait_landed` then reports failure, but the wrong character is already typed. | Suggested fix: Verify the full flagged span (`start..end`) with `range_for` first, then move the endpoints inside that verified range by `from`/`to`, so an insertion is always anchored to checked text. | Confidence: medium-high

4. Severity: important | inline_check.rs:1054, 1458-1463 (and 1104-1107) | Problem: Issue offsets count Unicode scalars (`text.chars()`), and `range_for` moves `TextUnit_Character` by that count. UIA providers do not count scalars: Chromium moves by grapheme cluster, and WPF/RichEdit move by UTF-16 unit. Only CRLF drift is corrected. | Failure scenario: In WhatsApp, Slack or Discord (Chromium), the user types "Thanks ❤️ see you tomorow". "❤️" is 2 scalars but 1 grapheme, so every issue after it is off by one. Every `range_for` read-back fails, and "tomorow" gets no underline. Each extra emoji adds drift. Fixes after an emoji fail with "could not build a verified range", or misplace the text (finding 3). | Suggested fix: When the raw/CRLF candidates fail, add a candidate that counts graphemes or UTF-16 units up to the offset, chosen once per field by checking which unit the provider uses. | Confidence: medium

5. Severity: important | inline_check.rs:1015-1019, 1066, 1385-1411 | Problem: The lint runs on the visible range only, and that range starts at the first visible line, which in wrapped or scrolled text is usually mid-sentence. Harper flags sentence-start capitalization (the "capitalize um at sentence start" comment in proofread.rs confirms the lint fires), and Capitalization is Grammar, so Fix all applies it. | Failure scenario: A long Notepad or Chromium textarea is scrolled so the top line reads "onto the next page and then…". A blue "capitalize" underline appears on "onto", and Fix all changes it to "Onto" in the middle of a sentence. | Suggested fix: Grow the checked range back to the start of its sentence or paragraph (TextUnit_Paragraph or ExpandToEnclosingUnit), or drop issues that touch the first word of a range that starts mid-text. | Confidence: medium

6. Severity: minor | inline_check.rs:471-474, 490-493, 506-509, 515-518, 1254-1257, 1362/1369-1371 | Problem: The user's own typed text goes into the log file: the flagged text and replacement on every fix, dismissed and added words, and up to 256 chars of the selected text when selection confirmation fails. Settings > System > Logs makes logs easy to copy and share. | Failure scenario: A user shares logs for a bug report, and the logs contain fragments of private messages typed in WhatsApp or email. | Suggested fix: Log lengths and kinds instead of text, or redact unless a debug flag is set. | Confidence: high

7. Severity: minor | inline_check.rs:510, 1108 | Problem: Dismiss stores the lowercased flagged text and then hides every issue on that exact text, in every app, for the session. That is reasonable for spelling, but grammar spans are often common words. | Failure scenario: The user dismisses the "a" in "a apple" (or a GECToR issue on "is"). For the rest of the session, a real "a elephant" or "they is" is never underlined anywhere. | Suggested fix: For non-spelling categories, key dismissals by (kind, text, surrounding context), or only for that issue's position until the text changes. | Confidence: high

8. Severity: minor | inline_check.rs:597-600 and 951/963-966; win_events.rs:156-160 (answer_probes, inline_check.rs:588-592) | Problem: `chromium_a11y::wake(fg)`, the system-wide probe answering and `GetFocusedElement` all run before the ignore-list check. Ignored Chromium/Electron apps (VS Code, Cursor, Antigravity, Windsurf) still get their accessibility trees turned on. | Failure scenario: With inline proofreading on, the user focuses VS Code, which is on the ignore list. Silent Voice still sends it the screen-reader probe, so VS Code builds its accessibility tree (CPU and memory), and with `editor.accessibilitySupport: auto` it may decide a screen reader is present. Every Chromium app launched later is woken by the probe answer too. | Suggested fix: Check the foreground exe against the ignore rules before `wake()` and before `GetFocusedElement`, and in `on_event` skip probe answers for ignored processes. | Confidence: medium-low

9. Severity: minor | squiggle.rs:1214-1218 (show_popup), 1068-1072 (picker) | Problem: The 340 px card is placed at the word's x with no right-edge clamp, and "fits above" is tested against y < 0, not the word's monitor. | Failure scenario: A word near the right edge of the screen (a chat app snapped right) opens the card partly off-screen, so the Dismiss and Fix all buttons cannot be clicked. On a monitor stacked above the primary (negative y), the card always opens below the word. | Suggested fix: Clamp the card to `MonitorFromPoint`/`GetMonitorInfo` work-area bounds. | Confidence: high

10. Severity: minor | inline_check.rs:1340-1343 | Problem: If `GetSelection` fails on the first try, `select_confirmed` waits 40 ms and returns Ok(None), and the fix is typed into a selection nobody checked. That contradicts its own "never type into an unconfirmed selection" rule. | Failure scenario: A provider that accepts `Select()` but does not implement `GetSelection` (or ignores Select): the replacement is typed at the user's caret and the flagged word stays as it was. | Suggested fix: Abort the fix unless the selection can be confirmed, or fall back to checking with `text_before` and a caret read. | Confidence: low

11. Severity: minor | inline_check.rs:960 vs 971 | Problem: `CurrentIsPassword` is checked on the outer focused element only. When `resolve_text_element` switches to the keyboard-focused descendant (the WebView2-host path), that descendant is never checked. | Failure scenario: In a WinUI/WebView2 host showing a login page, the focused element is the bridge pane (not a password field), the resolved descendant is the password input, and it is read and linted. In practice Chromium masks the value, so the exposure is small. | Suggested fix: Re-check `CurrentIsPassword` on the resolved element. | Confidence: low

12. Severity: minor | squiggle.rs:180-203 (spawn_wheel_hook from `spawn`), called unconditionally at inline_check.rs:290 | Problem: The system-wide WH_MOUSE_LL hook is installed at startup and kept for the life of the process, even when inline proofreading is off. This is separate from the known Alt+Shift+G issue (c). | Failure scenario: A user turns inline proofreading off, but every mouse event on the PC still round-trips through Silent Voice's hook thread. When the process is starved (GECToR or CPU saturation, or it is suspended), the cursor can stutter, up to LowLevelHooksTimeout per event. | Suggested fix: Install the wheel hook only while proofreading is enabled, and remove it when the toggle goes off. | Confidence: medium-low

CLEAN:
- Editability gate, CRLF range_for for non-empty ranges, layered-window popup and overlay: present and unchanged (hard rules respected).
- GDI and handle hygiene: fonts, brushes, pens, DCs and the DIB are released in render_popup, apply and push_overlay. Overlay and Popup Drop destroy their windows. OpenProcess handles are closed. SAFEARRAYs are destroyed on every path in read_rects.
- Panic safety: poll_once, the lint, the rewrite phase and the overlay `run` are all wrapped in catch_unwind. HK_JUMP's `infos[popup.info_idx]` cannot go out of bounds given the popup_still_valid checks.
- Stale-index handling: clicks and keys are read after the new list is checked against the popup, and an outdated popup is hidden before acting. Fix requests carry expected text and are re-verified against live text.
- Lint worker: debounce, generation-based cancel, dropping stale results and the `r.text == last_text` gate are correct. rebase_issues and TextEdit::between have no underflow or overlap.
- RectCache and anchor logic: edit-point invalidation, field-move clear and mixed-frame discard look correct.
- WinEvents: per-pid hooks, LOCATIONCHANGE filter, PENDING/rearm coalescing and thread-message setup are correct.
- chromium_a11y: SendMessageTimeout with SMTO_ABORTIFHUNG and a 100 ms cap; probe answered with PostMessage, which does not block.
- UIA call timeouts (CUIAutomation8, 1.5 s) and the SlowApps circuit breaker work as described.
- fix_input: smallest_edit is correct on char offsets; SendInput is one batch; only modifiers actually held get released.
- inline_rules.json and is_ignored_app: valid JSON, user file read first, a broken user file falls back to the defaults.
- learned_issues: bounds and edge checks are correct, and the TTL is enforced.
```

### Frontend plumbing (bridge, stores, hooks)

```text
COVERAGE (all read top to bottom with Read; the two long files were read in pages)
- src/services/tauriBridge.ts: 1037 lines, read fully: yes
- src/services/catalog.ts: 832, yes
- src/services/catalog.test.ts: 107, yes
- src/services/modelMetrics.ts: 151, yes
- src/services/modelMetrics.test.ts: 85, yes
- src/services/modes.ts: 126, yes
- src/services/recommend.ts: 65, yes
- src/services/recommend.test.ts: 75, yes
- src/services/agentSetup.ts: 31, yes
- src/services/agentSetup.test.ts: 24, yes
- src/services/appThemes.ts: 36, yes
- src/services/format.ts: 13, yes
- src/services/updater.ts: 42, yes
- src/services/priceLabel.test.ts: 21, yes
- src/services/transcriptParagraphs.test.ts: 11, yes
- src/stores/settingsStore.ts: 352, yes
- src/stores/historyStore.ts: 150, yes
- src/stores/modelStore.ts: 333, yes
- src/stores/statsStore.ts: 130, yes
- src/stores/statsStore.test.ts: 65, yes
- src/stores/tauriStorage.ts: 78, yes
- src/stores/updateStore.ts: 86, yes
- src/stores/uiStore.ts: 18, yes
- src/stores/announceStore.ts: 20, yes
- src/hooks/useRuntimeSync.ts: 250, yes
- src/hooks/usePipeline.ts: 76, yes
- src/hooks/useAutoVoiceDetection.ts: 22, yes
- src/hooks/useHardwareInfo.ts: 20, yes
- src/hooks/useResolvedTheme.ts: 21, yes
- src/types/index.ts: 318, yes
- src/App.tsx: 306, yes
- src/main.tsx: 13, yes
Also checked: every invoke name in tauriBridge.ts is registered in lib.rs `generate_handler!` (none missing). Argument names match the Rust parameters for every command I compared (update_runtime_config, set_behavior, set_active_mode, set_tts, api_test_stt `model`, meeting_summarize, meeting_start `recordOnly`, meeting_retranscribe, meeting_audio_clip, download_llama_asr, download_model, download_tts_model, inline_fix, stop_and_transcribe, set_overlay_size, hf_*). I also checked zustand 5.0.14's persist source and tauri-plugin-store 2.4.3's Rust `build_inner`.

FINDINGS

1. Severity: important | src/hooks/useRuntimeSync.ts:134-137 (with src/stores/settingsStore.ts:246-247) | Problem: `deleteProvider` never clears `stt_cloud_provider_id`. When `active_stt_model` is "" the effect hits `if (!model && !sttProvider) return;`, so Rust never gets told to stop using the cloud. Rust keeps `stt_source: "cloud"` and the deleted provider's base URL and API key. | Failure scenario: someone who dictates only through cloud STT (no local model picked) deletes the provider, or unticks its "STT" use, to stop audio going to the cloud. Every dictation still uploads audio to that provider with the old key until the app restarts. After the restart Rust falls back to its default `base.en`, which may not be downloaded, so dictation fails. | Suggested fix: clear `stt_cloud_provider_id` in `deleteProvider` / when "stt" is unticked, and always push `stt_source: "local"` when no provider resolves, even if `model` is empty. | Confidence: high (code path); medium on how many users have an empty local model.

2. Severity: important | src/stores/tauriStorage.ts:23-31 and 53-61 | Problem: the one-time migration copies the old localStorage blob into settings.json but never deletes it, and in Tauri all later writes go only to the store. WebView2 localStorage keeps a frozen copy of the old settings, including provider `api_key`s. The copy is restored whenever settings.json comes back empty. | Failure scenario: (a) a user rotates or deletes an API key in Cloud providers, but the old key stays in plaintext in the WebView2 Local Storage folder. (b) A user deletes settings.json to reset the app, or plugin-store ignores a corrupt file (`let _ = store_inner.load()` gives an empty store). On the next launch the frozen localStorage copy is migrated back, and they get months-old settings, old providers and revoked keys instead of a fresh start. | Suggested fix: call `localStorage.removeItem(name)` right after a successful `store.set`/`store.save()` in the migration branch. | Confidence: high.

3. Severity: minor | src/stores/historyStore.ts:144-148 | Problem: the comment says "In Tauri the file is authoritative; skip rehydrating stale localStorage", but `persist` uses default localStorage with `skipHydration: false` and no `partialize`. So in the desktop app every dictation's full text is also mirrored into WebView2 localStorage. The whole list (up to 1000 entries) is re-serialized on the UI thread on every add, edit or delete. | Failure scenario: a user wipes `%APPDATA%\SilentVoice` (or history.json) expecting their dictated text gone. Up to 1000 transcripts stay in the WebView2 Local Storage folder outside the data root. | Suggested fix: in Tauri, give persist a no-op storage (or `partialize: () => ({})`) so only the browser preview uses localStorage. | Confidence: high.

4. Severity: minor | src/hooks/usePipeline.ts:34, 51, 75 | Problem: `activeModeId` is an effect dependency, so changing the writing style tears down and re-registers all four Tauri listeners. A `pipeline://result` emitted between the unlisten and the new `listen` IPC is dropped. Rust has already appended that entry (hotkey.rs:1372), but the frontend's next `saveHistory` overwrites history.json with a list missing it. `history::save` then also deletes its clip, because clip_id < newest_entry_id (history.rs:65-71). | Failure scenario: the user switches style in the dashboard just as an LLM-processed dictation finishes. That dictation never shows in History or stats, and the next dictation's save permanently removes it and its audio from disk. | Suggested fix: drop `activeModeId` from the deps and read it via `useSettingsStore.getState()` inside the handler. | Confidence: medium (narrow window, severe result).

5. Severity: minor | src/stores/updateStore.ts:78-84 (UI: src/App.tsx:225-276) | Problem: `installNow` stores `error`, but nothing reads it (only App.tsx uses the store, and never `error`). `cancel()` only flips a module flag. | Failure scenario: the user clicks "Update available" and the download or signature check fails. The spinner vanishes and the button reappears with no message, and every retry repeats silently. Pressing the ✕ during download changes nothing on screen until the whole download ends. A cancel pressed during `update.install()` is ignored and the app relaunches. | Suggested fix: show `error` under the update button and switch the bar to a "Cancelling…" state when cancel is pressed. | Confidence: high.

6. Severity: minor | src/hooks/useRuntimeSync.ts:56-63 | Problem: `gpu_auto_checked` is missing from DEFAULT_SETTINGS, so for every existing install the one-time check runs and sets `use_gpu: true` on a strong card. It can't tell an explicit earlier "off" from "never set". | Failure scenario: a user with an NVIDIA/AMD card turned "Use GPU" off because Vulkan transcription crashed or garbled output. After updating, the app silently turns it back on and the crashes return. | Suggested fix: only auto-enable when the persisted state has never had `use_gpu` changed from the default (e.g. skip if `onboarded` and `use_gpu === false` was saved), or ask once. | Confidence: medium.

7. Severity: minor | src/App.tsx:73-86, 105 | Problem: the UI waits only for `onFinishHydration`. In zustand 5.0.14 a rejected hydration (JSON.parse of the stored string, a throwing `merge`, or `store.get` rejecting at tauriStorage.ts:41) goes to `.catch`, which never sets `hasHydrated` or fires the finish listeners. | Failure scenario: a user hand-edits settings.json and breaks the inner JSON string. Every launch shows only the title bar over a blank window, with no error and no way to recover. | Suggested fix: pass `onRehydrateStorage: () => (_s, err) => …` and treat an error as hydrated with defaults (and log it). | Confidence: medium (needs a corrupted value).

8. Severity: minor | src/App.tsx:259-266 / src/stores/updateStore.ts:76-77 | Problem: "Update available" is clickable while a Notetaker meeting is recording (the sidebar even shows the red dot), and `install()` + `relaunch()` kill the process. | Failure scenario: mid-meeting, the user clicks the update button and the app quits and relaunches, ending the recording abruptly. | Suggested fix: disable the button or ask for confirmation while `recordingMeeting` (or a dictation) is active. | Confidence: medium on the behaviour; I did not check how much audio meeting_job has already flushed.

9. Severity: minor | src/types/index.ts:165 | Problem: an example comment contains what looks like a real personal email address, committed to the repo (which ships public releases). | Failure scenario: anyone browsing the source harvests the address. | Suggested fix: replace it with a placeholder like `me@example.com`. | Confidence: high.

CLEAN
- Invoke names and camelCase→snake_case argument names: all match lib.rs, and every bridge command is registered.
- useRuntimeSync ordering: all push commands are sync `fn` (run in IPC order); vocabulary/model changes are debounced Rust-side (1.5 s GEN check); setBehavior is debounced at 150 ms. No old-push-wins race found.
- Frontend/backend defaults: DEFAULT_SETTINGS matches RuntimeConfig::default (vocab strength 1.5, toggle_mode, sensitivity 50, chunk_on_silence, clip limit 20, sounds, hotkeys).
- Settings migrate/merge: deep-merges new keys; hotkey self-heal set is a superset of HotkeyRecorder's; built-in mode refresh respects `customized`.
- tauriStorage load gate: separate instances share one Rust store (plugin-store 2.4.3 returns the existing resource per path), so settings and stats don't clobber each other.
- Listener cleanup: every listenEvent in App/usePipeline/useRuntimeSync is unlistened on cleanup; matchMedia listener removed; useHardwareInfo has an alive guard.
- Store subscriptions: primitive per-field selectors, no whole-store subscriptions re-rendering the app.
- Logging: no user text or API keys logged in the frontend (only error objects and the update version).
- catalog.ts / modelMetrics / recommend / agentSetup / appThemes / format / modes: logic consistent, TOML/JSON/shell quoting correct; STT file-name invariant respected (hard rule).
- modelStore: download/cancel/remove state transitions and the progress event handling are consistent; list_downloaded_* are infallible in Rust.
- statsStore seeding: guarded by `seeded` and waits for stats hydration.
```

### Audio, transcription engines

```text
COVERAGE:
- src-tauri/src/audio/mod.rs: 13 lines, read fully: yes
- audio/capture.rs: 382, yes
- audio/gate.rs: 150, yes
- audio/vad.rs: 145, yes
- audio/segmenter.rs: 383, yes
- audio/echo.rs: 655, yes
- audio/decode.rs: 260, yes
- audio/live.rs: 292, yes
- audio/longform.rs: 330, yes
- audio/system_audio.rs: 141, yes
- audio/system_audio_macos.rs: 124, yes
- audio/system_audio_linux.rs: 150, yes
- transcription/mod.rs: 2, yes
- transcription/server.rs: 173, yes
- transcription/whisper.rs: 495, yes
- system/sherpa_stt.rs: 1485, yes (read in four parts)
- system/sherpa.rs: 412, yes
- system/sherpa_layout_tests.rs: 29, yes
- system/diarize.rs: 518, yes
- onnx.rs: 19, yes
I also read CLAUDE.md, ADR 0001 and 0002, and grepped HANDBOOK and PORTING. To check callers I opened parts of hotkey.rs, meeting_job.rs, transcribe_job.rs, lib.rs, job.rs, paths.rs, Cargo.toml and scripts/fetch-sidecars.sh.

FINDINGS:

1. Severity: important | src-tauri/src/onnx.rs:15 (used by audio/vad.rs:29) | Problem: `ensure_runtime` only looks for `sherpa/onnxruntime.dll`. Mac and Linux ship `libonnxruntime.dylib` / `libonnxruntime.so` (fetch-sidecars.sh:100 copies `libonnxruntime.*`), so this always returns None there and Silero VAD never loads. | Failure scenario: On macOS or Linux, every `speech_mask` returns None. The dictation gate falls back to the plain loudness gate, so fans and keyboard clicks count as speech. Background chunking turns itself off. The Notetaker chunker marks every frame as speech (longform.rs:62), so silent or music stretches go to the transcriber, which invents lines like "Thank you." Turn-splitting at pauses never fires. Long sherpa clips use fixed windows. The same root cause also disables GECToR and CoEdIT, which call `ensure_runtime`. Nothing reports any of this: the VAD tests skip when the model is missing, so CI stays green. | Suggested fix: Look for `library_filename("onnxruntime")`, as sherpa.rs:184 already does. | Confidence: high

2. Severity: important | src-tauri/src/transcription/server.rs:133-146 (called from whisper.rs:275-280) | Problem: `wait_ready` polls the port for up to 120 s and never checks whether the whisper-server child has already exited. | Failure scenario: The model file is truncated or corrupt, or Vulkan runs out of VRAM while loading. whisper-server exits within a second, but the pill sits on "processing" for 2 minutes before the CLI fallback runs. The next dictation sees the dead child (`is_running` → false), restarts it, and waits another 120 s. That repeats on every dictation. | Suggested fix: In the wait loop, check the stored `Child` with `try_wait()` and fail at once if it has exited. | Confidence: high

3. Severity: important | src-tauri/src/transcription/whisper.rs:158 vs 378 and 401 (plus hotkey.rs:405-410) | Problem: Dictation builds the server key from `prompt_for(lang, vocabulary)`, but `preload` builds it from the raw vocabulary. For a non-Latin language with an all-ASCII vocabulary, the two keys never match. | Failure scenario: Language "bn", vocabulary "Claude, Tauri", vocabulary on. Preload starts the server with the ASCII prompt, which is the romanising prompt the guard exists to block, under one key. The first dictation's key has no prompt, so it kills that server and cold-loads the model again. With idle-unload on (`model_unload_minutes > 0`), every key press runs preload. So every dictation does two full model reloads: preload's, then dictation's. | Suggested fix: Have `preload` build the vocabulary with the same `prompt_for(lang, …)` call. | Confidence: high

4. Severity: minor | src-tauri/src/transcription/whisper.rs:264 and server.rs:79-80,95 | Problem: Language and prompt are fixed on whisper-server's command line and are part of the restart key. The /inference endpoint also accepts `language` and `prompt` with each request, so a language change does not need a restart. | Failure scenario: In a Notetaker job where the redo language kicks in (transcribe_job.rs:314-326 switches the rest of the job to, say, "bn"), meeting pieces run with "bn" while hotkey dictation uses the configured "auto". Each dictation during the meeting restarts the server with a full model reload, and the next meeting piece reloads it again. | Suggested fix: Start the server keyed only on model, GPU and threads, and send `language` and `prompt` as multipart fields in `server::transcribe`. | Confidence: medium (relies on whisper.cpp server reading per-request `language`/`prompt`)

5. Severity: minor | src-tauri/src/transcription/server.rs:95 and whisper.rs:196-197 | Problem: The vocabulary prompt reaches whisper-server and whisper-cli through argv. Both have a narrow `main`, so on Windows the C runtime converts it to the ANSI code page. This is the same failure sherpa.rs:3-9 documents for the TTS CLI. | Failure scenario: A Bangla user with a Bangla-script vocabulary (which `prompt_for` deliberately keeps, test at whisper.rs:456) gets "????" as Whisper's initial prompt. That biases the decoder with junk instead of their words. | Suggested fix: Send the prompt in the /inference request body as UTF-8 (same change as #4). | Confidence: medium

6. Severity: minor | src-tauri/src/audio/echo.rs:125-128,180-182 (caller meeting_job.rs:478-496) | Problem: The sys buffer is only trimmed relative to `done`, which only moves forward when mic audio arrives. If the mic track dies, the computer's sound keeps piling up in `EchoGate.sys` with no limit. | Failure scenario: A Bluetooth headset disconnects 10 minutes into a 3-hour call (`Msg::Failed(You)`). The Others track keeps calling `push_sys`, and memory grows about 230 MB per hour until Stop. | Suggested fix: Cap `sys` (for example, trim to `sys_end - WIN - WAIT`) when the mic falls behind, or stop feeding the gate once the mic track has failed. | Confidence: high

7. Severity: minor | src-tauri/src/audio/gate.rs:61 and 78 | Problem: `trim_silence` runs Silero over the whole clip twice, once at the user threshold and once at 0.5, although the probabilities are identical. | Failure scenario: Every dictation, every segmenter chunk and every Notetaker piece pays a second full VAD pass. On a 60 s dictation that is about 1,875 extra frames of inference added to the wait after release. | Suggested fix: Return the per-frame probabilities once and threshold them twice. | Confidence: high

8. Severity: minor | src-tauri/src/audio/segmenter.rs:182 | Problem: Each 250 ms poll calls `vad::speech_mask`, which starts from a fresh zero LSTM state. `speech_mask_from` with a carried state exists for exactly this case, and longform.rs:27-28 already uses it. | Failure scenario: The first frames of each poll come back with low speech probability during continuous speech. A word gap of about 200-250 ms next to a poll boundary can then pass the 300 ms "breath" rule after 5 s of talking, so the chunk is cut there instead of at a real breath, and it gets less context. | Suggested fix: Keep one `vad::State` in the worker and call `speech_mask_from`. | Confidence: medium

9. Severity: minor | src-tauri/src/audio/capture.rs:191 (buffer at 19/200-213) | Problem: The mic buffer is never capped, and at stop it is cloned whole before resampling, which briefly doubles memory. | Failure scenario: The user double-taps to lock recording and forgets it. At 48 kHz that is about 690 MB per hour; on Stop the clone plus the resampled copy push past 1.5 GB per hour of recording. On an 8 GB machine a failed allocation aborts the app (release builds use `panic = "abort"`) and all the audio is lost. | Suggested fix: Use `std::mem::take` on the buffer at stop, and set a maximum recording length that auto-stops. | Confidence: medium

10. Severity: minor | src-tauri/src/transcription/server.rs:131-139 | Problem: Any HTTP reply on 127.0.0.1:8090 counts as "our whisper-server is ready". | Failure scenario: Another program already listens on 8090. Our server fails to bind and exits, `wait_ready` succeeds at once against the other program, and /inference fails. The CLI fallback then cold-loads the model, and on the next dictation `is_running` sees the dead child and spawns another doomed server. Result: a model load on every dictation and double CPU/RAM. | Suggested fix: Also check that our child is alive (see #2), or probe a whisper-server-specific reply. | Confidence: medium

11. Severity: minor | src-tauri/src/audio/decode.rs:50-51 and 147-148 | Problem: A file reporting `sample_rate = Some(0)` divides by zero when computing `duration_ms`. If that were survived, `Resampler::new(0, …)` gives `step = 0`, and the push loop never moves `pos`, so it loops forever while filling memory. | Failure scenario: A corrupt or crafted WAV with a zero rate field dropped into "Transcribe a file" aborts the whole app (`panic = "abort"`), assuming symphonia passes the zero through. | Suggested fix: Reject `sample_rate == 0` in `audio_track` with the UNSUPPORTED message. | Confidence: low

12. Severity: minor | src-tauri/src/system/sherpa_stt.rs:261 (same pattern at 316, 381, 414-417, 916-917; diarize.rs:150 and 208) | Problem: Model paths are passed to sherpa as UTF-8. On Windows, sherpa and onnxruntime open narrow paths using the ANSI code page. | Failure scenario: A user whose Windows profile folder has non-ASCII characters (`C:\Users\Дмитрий\AppData\Roaming\SilentVoice\...`) gets "could not load the Parakeet model (files may be corrupted — re-download it)". Re-downloading never helps. The same applies to speaker labels and punctuation. | Suggested fix: Pass the 8.3 short path (`GetShortPathNameW`) on Windows when the path is not ASCII. | Confidence: low

13. Severity: minor | src-tauri/src/audio/live.rs:164-173 | Problem: The meeting capture accepts only F32 and I16 input formats, while dictation capture (capture.rs:169) also handles U16. | Failure scenario: A mic whose default format is U16 dictates fine, but starting a meeting fails with "Unsupported audio format". | Suggested fix: Add the U16 (and I32) branches here as in capture.rs. | Confidence: low

14. Severity: minor | src-tauri/src/audio/vad.rs:84 | Problem: Silero v5 (the onnx-community model) expects each 512-sample frame to be preceded by the previous frame's last 64 samples, as the official wrapper does. This code feeds bare 512-sample frames. | Failure scenario: Speech probabilities come out lower than they should, so soft word onsets are judged non-speech. The thresholds were tuned on top of this, so the effect is degraded detection rather than a hard failure. | Suggested fix: Prepend the 64-sample context to each frame (input 576) and carry it in `State`. | Confidence: low

CLEAN:
- capture.rs: the real-time callback copies under the lock and resamples outside it; a mic that fails to open is reported; channel downmix and the WAV writer are correct.
- longform.rs: cuts stay on frame boundaries, every sample comes out exactly once, and a VAD failure counts as speech rather than being dropped.
- segmenter.rs: the generation counter, the single-lock prefix, and the hallucinated-chunk stop rule have no torn-read or double-paste path. The prefix snapshot in hotkey.rs is taken before an in-flight chunk can land.
- echo.rs: index arithmetic in `release`/`window`/`trim`, the GCC-PHAT bin loop, and the `without_echo` padding and overlap-add bounds are correct.
- decode.rs: the streaming resampler carries position across pushes; ResetRequired and damaged frames are handled.
- live.rs: ClockPad padding and the MAX_PAD cap are correct; stop joins the thread and delivers the last chunk.
- system_audio (Windows/macOS/Linux): libpulse loads at runtime, FFI pointers stay valid, the reader thread is not joined (by design), and the macOS stream stops on drop.
- whisper.rs: no shell is involved (sidecar args and `Command::arg`), so no command injection; `clean_output`/`strip_pause_ellipsis` are safe on Unicode; cloud failure falls back to the local model.
- sherpa.rs / sherpa_layout_tests.rs: the version pin is checked before any struct is passed, onnxruntime is pre-loaded by absolute path, and layout tests cover every FFI struct.
- sherpa_stt.rs: CStrings outlive the create calls, results and streams are freed, the hotwords path sets bpe and bpe_vocab together, `merge_punct` slicing stays on character boundaries, and segment bounds are gapless.
- diarize.rs: FFI results and segments are freed and slice lengths come from `count`; `voices`, `fill_in`, `split_at_speakers` and `who_spoke` handle empty input and missing voiceprints.
```

### Grammar engines, Mac/Linux inline

```text
COVERAGE:
- src-tauri/src/proofread.rs: 646 lines, read fully: yes
- src-tauri/src/gector.rs: 704 lines, read fully: yes
- src-tauri/src/coedit.rs: 391 lines, read fully: yes
- src-tauri/src/rewrites.rs: 260 lines, read fully: yes
- src-tauri/src/system/inline_unix.rs: 333 lines, read fully: yes
- src-tauri/src/system/ax.rs: 538 lines, read fully: yes
- src-tauri/src/system/atspi.rs: 692 lines, read fully: yes
(I also read CLAUDE.md, PORTING.md and docs/grammar-vs-grammarly.md. To confirm how this code is called I checked: hotkey.rs:1160-1204, lib.rs:598-621, squiggle_overlay.rs:120-209, SquigglePopup.tsx, inline_check.rs:633-644, the 968 area, inline_types.rs, registry.rs:333-349, Cargo.toml [profile.release], and the local tao-0.37.3 and glib-0.18.5 sources.)

FINDINGS:

1. Severity: critical | coedit.rs:229 (called with the whole dictation from hotkey.rs:1191) | Problem: decoding stops after `min(enc_len+16, 128)` tokens. A cut-off output passes every guard: it is shorter, so no length reject; digits are only checked if the lost tail had any; and the "kept >= 50% of words" check counts input words against a set of output words, so the surviving first part plus repeated common words clears 50%. | Failure scenario: CoEdIT grammar is on, and the user dictates a ~60 s paragraph (~150 words, ~190 T5 tokens). Decoding stops at 128 tokens, about 100 words. Most input words still appear in the output (well over 50%), so the cut text is accepted. The last ~50 words are never pasted, which breaks the "user never loses words" rule. | Suggested fix: if the loop ends without producing EOS (token 1), return `text` unchanged; or split the input into sentences before calling the model. | Confidence: high

2. Severity: important | coedit.rs:176 / coedit.rs:299 | Problem: characters missing from T5's vocabulary turn into `<unk>`, and `decode(.., true)` removes them. No guard catches this, because one lost word rarely drops the kept ratio below 50% and the digit check is ASCII-only. | Failure scenario: dictating "Send the file to 张伟 tomorrow please" (or text with an emoji, `<`, `{`) with CoEdIT on gives "Send the file to tomorrow please." The name is silently deleted from the pasted text. | Suggested fix: if `encoding.get_ids()` contains the tokenizer's unk id, skip the model and return the input. | Confidence: medium

3. Severity: important | atspi.rs:331-340 with atspi.rs:162-179 and 404 | Problem: `pump()` calls `g_main_context_iteration(NULL, 0)` on the default context. tao takes ownership of that context on the GTK main thread for the app's whole life (`MainContext::default().with_thread_default`, and glib-0.18.5 `with_thread_default` calls `acquire()`). So the watcher's non-blocking iteration can never take it and never dispatches anything. libatspi's D-Bus watch sits on the default context, so `on_focus` runs on the main thread and writes the main thread's thread-local `FOCUSED`. The watcher reads its own copy, which stays null. | Failure scenario: on any Linux/X11 desktop, inline proofreading logs "nothing focused yet" forever and never draws an underline. On top of that, libatspi's state is touched from two threads at once (main-thread dispatch while the watcher makes calls), and libatspi is not thread-safe. | Suggested fix: give AT-SPI its own `GMainContext` on the watcher thread (`atspi_set_main_context` with a context the watcher owns and iterates), or store focus in a Mutex/atomic that the watcher reads. | Confidence: medium-high

4. Severity: important | inline_unix.rs:186-193 with ax.rs:243-245 and squiggle_overlay.rs:134-150 | Problem: the popup is a normal window (only `.focused(false)`, no `accept_first_mouse`). Clicking it activates Silent Voice, so on the next poll (90 ms) `focused_field()` returns "own element focused" on macOS, or "stale focus"/read-only on Linux. `poll_once` then returns no squiggles, and the watcher calls `backend::forget()` plus `hide_popup()`. That throws away the retained element whose whole purpose is to survive this focus change. | Failure scenario: on macOS the user clicks a suggestion. With wry's default `accept_first_mouse=false`, the first click only activates the window, so the button's `onClick` never fires. Within 90 ms the popup is hidden and PENDING is cleared, so any later `inline_fix` returns false. Fixes effectively cannot be applied from the popup. | Suggested fix: do not forget or hide while the pointer is over the popup or focus is in Silent Voice's own process (keep PENDING until a timeout or a real focus change), and set `accept_first_mouse(true)` on the popup. | Confidence: medium-high

5. Severity: important | proofread.rs:306-310 (inputs come from gector.rs:474-494) | Problem: a zero-width GECToR `$APPEND_` edit is re-anchored to the previous alphanumeric word as `prev_w.text + suggestion` over `prev_w.start..start`. Any text between that word's end and the insertion point (sentence punctuation, spaces, a comma, the rest of a hyphenated word) is replaced away. | Failure scenario: in "I went home. Was tired.", GECToR tags `$START` with `$APPEND_I`, an insert at "Was". The issue becomes range "home. " with suggestion "homeI ". The underline sits on "home. ", and accepting it gives "I went homeI Was tired." (the period and space are deleted). | Suggested fix: re-anchor only when `prev_w.end == start`; otherwise keep the zero-width insert, or build the suggestion from `chars[prev_w.start..start]` + replacement. | Confidence: high

6. Severity: important | gector.rs:621-627 (and the unbounded insert at 424) | Problem: when the per-sentence cache reaches 256 entries it is wiped completely. Every lint while typing adds a new key for the half-typed sentence, so the cache fills regularly and the next lint re-runs GECToR on every sentence in the field. The gated-sentence insert at 424 also skips the size check. | Failure scenario: the user is typing in a field with ~60 sentences. After ~200 lints the cache clears, and the next lint runs ~60 model passes (50-210 ms each). On Mac/Linux `inline_unix` calls the uncancellable `check()` on the watcher thread, so underlines freeze for 3-12 s. On Windows the lint worker stalls the same way, which may explain the 8.4 s lint delay still open in grammar-vs-grammarly.md step 7. | Suggested fix: use LRU eviction, or don't cache the unterminated last sentence, so the finished sentences survive. | Confidence: medium-high

7. Severity: important | ax.rs:274 | Problem: macOS reads the whole `AXValue` with no length cap. Windows (GetText 6000) and Linux (`MAX_TEXT` 6000, atspi.rs:398) both cap it. The full text then goes through Harper and GECToR synchronously on the watcher thread whenever it changes. | Failure scenario: typing in a 20k-word TextEdit/Pages/Notes document copies megabytes over IPC every 90-400 ms. Each keystroke runs Harper on the whole document plus GECToR on hundreds of sentences, which with finding 6 thrashes the 256-entry cache. Underlines lag by tens of seconds and a CPU core stays busy. | Suggested fix: cap at 6000 chars like the other platforms, or read `AXStringForRange` around the visible or caret range. | Confidence: high

8. Severity: important | ax.rs:247-250 | Problem: the password guard compares `AXRole` with "AXSecureTextField", but that string is a subrole (`kAXSecureTextFieldSubrole`). Password fields report role `AXTextField`, so the guard never fires and secure fields go through the normal path. PORTING.md already lists `secure_field.rs` as missing on Mac; this guard is the only protection, and it does nothing. | Failure scenario: an app whose secure field exposes its value in cleartext (many, like Chromium, mask it with bullets) gets its password spell-checked. Spelling suggestions for the password then appear in a popup next to the field on screen. | Suggested fix: also read `AXSubrole` and reject "AXSecureTextField". | Confidence: medium (high that the check is dead; how much is exposed depends on the app)

9. Severity: important | atspi.rs:599-607 | Problem: the fix deletes the range, then inserts with `length = replacement.chars().count()`. GTK/ATK treat that length as bytes. Non-ASCII replacements get cut short or rejected as invalid UTF-8 after the delete has already succeeded, and there is no rollback. | Failure scenario: on Linux (once finding 3 is fixed) the user accepts "café" for "cafè". 4 bytes of a 5-byte string are not valid UTF-8, so `gtk_text_buffer_insert` refuses it and the word simply disappears; for "naïve" the result is "naïv". | Suggested fix: pass `replacement.len()` (bytes; Qt's `left(n)` also tolerates this) and re-insert the original text if the insert fails. | Confidence: medium

10. Severity: important | gector.rs:165-169, 268-276 (and inline_unix.rs:137-141, which expects a re-lint) | Problem: the GECToR cache key is only the sentence text, but cached results depend on the sensitivity thresholds (`label_thresh`/`gate_thresh`). Both watchers clear `last_text` on a sensitivity change specifically to re-lint, and get exactly the old results back. | Failure scenario: the user switches from Aggressive to Relaxed to get rid of false positives on the text in front of them. The same underlines stay for every sentence already seen (up to 256), so the setting looks broken. Going Relaxed to Aggressive keeps the cached empty results for gated sentences. | Suggested fix: add the sensitivity to the cache key, or clear the cache when sensitivity changes. | Confidence: high

11. Severity: minor | rewrites.rs:89-111 | Problem: when a rewrite only deletes words (`nlo == nhi`), the suggestion is "" over just those words, so accepting it leaves two spaces in a row. Rewrites must be shorter, so this is a common shape. | Failure scenario: "We will make it happen at some point soon." simplified to "We will make it happen soon." underlines "at some point". Accepting gives "We will make it happen  soon." | Suggested fix: for an empty suggestion, widen the range to include one neighbouring space, as the filler path in proofread.rs:342-346 already does. | Confidence: high

12. Severity: minor | ax.rs:196-209 | Problem: `AXEnhancedUserInterface=true` is set on every app that ever gets focus, not just Chromium/Electron, and it is never turned back off, even when inline proofreading is disabled. That attribute is known to make AX-driven window moves animate and lag, and to slow some apps. | Failure scenario: a user with Rectangle or Magnet finds window snapping animates sluggishly in every app they focused while the feature was on, until those apps restart. | Suggested fix: set only `AXManualAccessibility`, and only for Electron/Chromium apps, or restore the attribute on disable. | Confidence: medium

13. Severity: minor | gector.rs:222-224 / coedit.rs:162-164 | Problem: a failed load is not remembered, so every check tries `init_gector()` again while holding the GECTOR lock. | Failure scenario: `gector.onnx` exists but its sibling `gector.onnx.data` is missing or partial (registry.rs:337 says ORT loads it automatically). Every keystroke lint tries to build the ~100 MB session again, fails, and logs "Failed to load ONNX session". The result is disk/CPU churn and log spam. | Suggested fix: remember the failure (keyed by model file mtime) and stop retrying until the files change. | Confidence: medium

14. Severity: minor | lib.rs:610-611 with atspi.rs:652-673 / ax.rs:493-502 | Problem: `inline_fix` is a sync Tauri command, so it runs on the main thread. On Linux it blocks up to 1.5 s in `recv_timeout`. On macOS it makes AX IPC calls with no messaging timeout (the default is about 6 s against a hung app). A timed-out Linux request stays queued and is applied later, after the UI was already told it failed. | Failure scenario: the watcher is mid-lint or in a 1200 ms deep-idle sleep when the user clicks a fix. The whole app UI freezes for 1.5 s, the popup reports failure, and then the fix lands anyway. | Suggested fix: make the command `async` (or `#[tauri::command(async)]`), and drop queued requests that are older than the timeout. | Confidence: medium

15. Severity: minor | ax.rs (no `AXUIElementSetMessagingTimeout` anywhere) | Problem: Windows caps UIA calls at 1.5 s and has a slow-app circuit breaker. The Mac watcher makes up to 64+ AX calls per poll, each with the system default of about 6 s. | Failure scenario: the focused app beachballs, and the watcher blocks for N×6 s. Meanwhile the old underlines stay drawn, and float over whatever app the user switches to. | Suggested fix: call `AXUIElementSetMessagingTimeout` (e.g. 0.5 s) on the system-wide element and on each field element. | Confidence: medium

16. Severity: minor | ax.rs:102-105 | Problem: `copy_string_attr` wraps any returned CFTypeRef as a CFString without checking `CFGetTypeID`. | Failure scenario: a custom control with a settable numeric `AXValue` and an `AXSelectedTextRange` passes the gate. `to_string()` then sends `length` to an `__NSCFNumber`, the ObjC exception aborts the process, and `catch_unwind` cannot stop it. | Suggested fix: check `CFGetTypeID(raw) == CFStringGetTypeID()` before wrapping. | Confidence: low

17. Severity: minor | coedit.rs:288 | Problem: `partial_cmp(..).unwrap()` panics on a NaN logit. With `panic = "abort"` in release, that kills the whole app in the middle of a dictation. | Failure scenario: a NaN or inf from the int8 decoder on some unusual input crashes Silent Voice after recording, and the transcript is lost. | Suggested fix: use `f32::total_cmp`. | Confidence: low

18. Severity: minor | proofread.rs:356 (shown by SquigglePopup.tsx:113) | Problem: filler and remove issues carry an empty-string suggestion. The Windows card renders that as "Remove" (squiggle.rs:1191), but the Mac/Linux popup renders `{s}` as is. | Failure scenario: hovering "um" on macOS shows a popup whose only button is a blank row. | Suggested fix: render "" as "Remove" in SquigglePopup, matching Windows. | Confidence: high

CLEAN:
- proofread.rs Harper linter cache (keyed on vocabulary + disabled rules), same-span spelling merge, InsertAfter rendering, repeated-word and filler offsets: char-indexed and correct.
- proofread.rs `looks_like_code`: safe for short text and division.
- gector.rs byte-to-char offset resolution, the `$START` 7-char shift, subtoken→word mapping, agreement transforms: no byte-slice panics (the suffix checks guarantee ASCII endings).
- gector.rs/coedit.rs ONNX output shape checks before indexing; idle unload is safe because callers hold an Arc.
- rewrites.rs sentence finding (line breaks, decimals) and prefix/suffix diff index math: no out-of-range in any branch.
- inline_unix.rs: no user text is logged (only reason strings change); issue slicing uses `chars.get`; the anchor frame-discard logic is correct.
- ax.rs char→UTF-16 conversion in `bounds_for_range` and `replace_if_matches`, CF retain/release pairing, own-pid exclusion.
- atspi.rs: dlopen with a graceful fallback, every glib string, rect and GError freed, the 6000-char text cap, the expected-text check before a fix, the password-role and terminal guards.
```

### Gemini full report

#### Code & Bug Findings

1. **Sentence-start inline grammar fixes eat the period and fuse two sentences together**
- **Severity:** critical
- **Location:** [src-tauri/src/proofread.rs:243-259](../src-tauri/src/proofread.rs#L243-L259), [src-tauri/src/proofread.rs:306-311](../src-tauri/src/proofread.rs#L306-L311), [src-tauri/src/gector.rs:474-496](../src-tauri/src/gector.rs#L474-L496), [src-tauri/src/gector.rs:629-633](../src-tauri/src/gector.rs#L629-L633)
- **Problem:** When the GECToR model suggests adding a word or punctuation before the first word of a sentence (`w_id == 0`), [proofread.rs:306-310](../src-tauri/src/proofread.rs#L306-L310) expands the zero-width edit backward to the last entry in `words` so an underline can be drawn. Because `words` skips periods and spaces ([proofread.rs:244](../src-tauri/src/proofread.rs#L244)), on sentence 2 or later that pulls the edit start back onto the previous sentence's final word without keeping the punctuation and space between them.
- **Failure scenario:** You type `"I went home. We ate."` and GECToR suggests inserting `"Then "` at the start of `"We"` (`$APPEND_Then`). The underline spans `"home. "` through `"We"`, and clicking the fix replaces `"home. "` with `"homeThen "`, producing `"I went homeThen We ate."`.
- **Suggested fix:** Only attach `$APPEND_` edits onto the preceding word when the characters between `prev_w.end` and `start` contain no sentence-ending punctuation (or place `$START` insertions on the following word instead of looking backward).
- **Confidence:** high

2. **Rapid back-to-back dictations mix up app profiles, paste-target checks, and the pill's idle state**
- **Severity:** critical
- **Location:** [src-tauri/src/system/hotkey.rs:248-251](../src-tauri/src/system/hotkey.rs#L248-L251), [src-tauri/src/system/hotkey.rs:344-348](../src-tauri/src/system/hotkey.rs#L344-L348), [src-tauri/src/system/hotkey.rs:385](../src-tauri/src/system/hotkey.rs#L385), [src-tauri/src/system/hotkey.rs:738](../src-tauri/src/system/hotkey.rs#L738), [src-tauri/src/system/hotkey.rs:775-777](../src-tauri/src/system/hotkey.rs#L775-L777), [src-tauri/src/system/hotkey.rs:986-1001](../src-tauri/src/system/hotkey.rs#L986-L1001), [src-tauri/src/system/hotkey.rs:1244-1247](../src-tauri/src/system/hotkey.rs#L1244-L1247), [src-tauri/src/system/hotkey.rs:1393-1399](../src-tauri/src/system/hotkey.rs#L1393-L1399)
- **Problem:** Once Dictation #1 releases the hotkey, `finalize_recording` frees `state.recorder` immediately before waiting at `PIPELINE.lock().await`, allowing Dictation #2 to start recording right away. Both dictations share mutable `state.active_app` and `state.target_hwnd` slots and end by calling `go_idle`, so an overlapping second dictation overwrites state needed by the first.
- **Failure scenario:** You finish a long dictation in Slack (`code`/Slack AI profile), switch to Notepad, and press the hotkey immediately to start Dictation #2; Dictation #1 waits on `PIPELINE`, wakes up reading Notepad's overwritten `active_app` and `target_hwnd`, treats Slack vs Notepad as a focus error (refusing to auto-paste and leaving text on your clipboard) or applies the wrong AI mode, and then hides/resets the pill to `"idle"` via `go_idle` while Dictation #2 is still recording.
- **Suggested fix:** Capture `active_app` and `target_hwnd` as local values at recording start/stop and pass them into `process_audio_pipeline`, and only emit `"idle"` / auto-hide if no newer recording or queued pipeline is active.
- **Confidence:** high

3. **Pure-insertion inline fixes (`from == to`) land too early on multiline Chromium/Electron text boxes**
- **Severity:** critical
- **Location:** [src-tauri/src/system/inline_check.rs:1260-1266](../src-tauri/src/system/inline_check.rs#L1260-L1266), [src-tauri/src/system/inline_check.rs:1416-1428](../src-tauri/src/system/inline_check.rs#L1416-L1428), [src-tauri/src/system/inline_check.rs:1433-1476](../src-tauri/src/system/inline_check.rs#L1433-L1476), [src-tauri/src/system/fix_input.rs:22-29](../src-tauri/src/system/fix_input.rs#L22-L29)
- **Problem:** When a fix only inserts missing characters (such as `"ok" -> "okay"` or adding a trailing period `"tomorrow" -> "tomorrow."`), `smallest_edit` produces an empty range (`from == to`) so `expected` in `range_for` is `""`. Candidate 0 shifts both offsets backward by `crlf_pairs_before`, and because any empty UIA range reads back `"" == ""`, `range_for` stops on Candidate 0 even in browsers/Electron apps where `\r\n` was not collapsed.
- **Failure scenario:** After 3 line breaks (`\r\n`) in a browser or Electron editor, you click to apply `"tomorrow" -> "tomorrow."`; `range_for` moves 3 characters too early and confirms `"" == ""`, so typing `"."` inserts a stray period inside `"tomo.rrow"` instead of at the end.
- **Suggested fix:** For empty `start == end` edits (or when `crlf_pairs_before > 0`), expand the range check by at least one surrounding character—or pass the whole non-empty token to `range_for` and collapse to the insertion endpoint afterward—so Candidate 0 cannot false-match `"" == ""`.
- **Confidence:** high

4. **Changing the hotkey drops your working shortcut before checking if the new one works, and saves broken settings anyway**
- **Severity:** important
- **Location:** [src-tauri/src/lib.rs:634-650](../src-tauri/src/lib.rs#L634-L650), [src/components/dashboard/Settings.tsx:68-75](../src/components/dashboard/Settings.tsx#L68-L75), [src/components/dashboard/Home.tsx:150-153](../src/components/dashboard/Home.tsx#L150-L153), [src/hooks/useRuntimeSync.ts:153-155](../src/hooks/useRuntimeSync.ts#L153-L155)
- **Problem:** `set_hotkey` unregisters your previous working shortcut *before* validating or registering the new one, with no rollback if registration fails. On the frontend, Settings writes the new key before `setHotkey` succeeds, Home never awaits or catches `setHotkey`, and `useRuntimeSync` silently swallows `.catch(() => {})`.
- **Failure scenario:** You click the hotkey box on Home or Settings and pick a combination already claimed by Windows or another app; Settings shows an error (or Home shows nothing at all), your previous shortcut is already unregistered so dictation stops working completely, and the UI displays the broken key until you pick another one.
- **Suggested fix:** Validate and rollback to the previous shortcut in `set_hotkey` if registering the new one fails (unregistering old only after parsing and re-registering on failure), and only persist `settings.hotkey` after `setHotkey` resolves.
- **Confidence:** high

5. **Tabbing through a form with the keyboard activates `HotkeyRecorder` and overwrites the hotkey with `Tab`**
- **Severity:** important
- **Location:** [src/components/shared/HotkeyRecorder.tsx:17](../src/components/shared/HotkeyRecorder.tsx#L17), [src/components/shared/HotkeyRecorder.tsx:38](../src/components/shared/HotkeyRecorder.tsx#L38), [src/components/shared/HotkeyRecorder.tsx:120-142](../src/components/shared/HotkeyRecorder.tsx#L120-L142), [src/components/shared/HotkeyRecorder.tsx:171-174](../src/components/shared/HotkeyRecorder.tsx#L171-L174)
- **Problem:** `HotkeyRecorder` has `tabIndex={0}` and enters recording mode automatically `onFocus`, while allowing bare `"Tab"` as a valid shortcut and cancelling normal key behavior (`e.preventDefault()`) during recording.
- **Failure scenario:** A keyboard user presses `Tab` to move through Settings (or Onboarding); landing on the hotkey box starts recording immediately, and pressing `Tab` again to move to the next control binds their global push-to-talk or read-aloud hotkey to `Tab` instead of moving focus.
- **Suggested fix:** Start recording only on explicit click or pressing `Enter`/`Space` (not `onFocus`), and treat bare `Tab` (without modifiers) as normal focus navigation instead of a captured shortcut.
- **Confidence:** high

6. **Onboarding shows a frozen 0% download progress bar and never validates your chosen hotkey**
- **Severity:** important
- **Location:** [src/App.tsx:105](../src/App.tsx#L105), [src/App.tsx:153-154](../src/App.tsx#L153-L154), [src/hooks/usePipeline.ts:68-70](../src/hooks/usePipeline.ts#L68-L70), [src/components/onboarding/Onboarding.tsx:197-208](../src/components/onboarding/Onboarding.tsx#L197-L208), [src/components/onboarding/Onboarding.tsx:308-311](../src/components/onboarding/Onboarding.tsx#L308-L311), [src/components/onboarding/Onboarding.tsx:378-385](../src/components/onboarding/Onboarding.tsx#L378-L385)
- **Problem:** `<Onboarding />` and `<Dashboard />` never mount at the same time ([App.tsx:105](../src/App.tsx#L105)), and the hooks that receive `download://progress` events (`usePipeline`) and sync shortcuts (`useRuntimeSync`) are only called inside `<Dashboard />`.
- **Failure scenario:** A first-time user clicks `"Download and continue"` on Step 0 and proceeds to mic check; the left-rail progress indicator (`selPct`) stays stuck at `0% · 0 MB left` the entire time the model downloads, and picking a conflicting shortcut on Step 2 never calls `setHotkey` so `hotkeyError` never appears.
- **Suggested fix:** Subscribe to `download://progress` (and pipeline/runtime sync) above the Onboarding/Dashboard split—or inside Onboarding as well—and call `setHotkey` on Step 2 with its error wired to `setHotkeyError`.
- **Confidence:** high

7. **Local Qwen3-ASR restarts `llama-server` without the turn lock, and `meeting_summarize` drops that lock too early**
- **Severity:** important
- **Location:** [src-tauri/src/llm/llama.rs:267-302](../src-tauri/src/llm/llama.rs#L267-L302), [src-tauri/src/lib.rs:275-288](../src-tauri/src/lib.rs#L275-L288), [src-tauri/src/lib.rs:1140-1150](../src-tauri/src/lib.rs#L1140-L1150)
- **Problem:** Local AI writing (`run_local_llm`) holds `LOCAL_LLM_TURN` across both model startup and `/chat/completions` so no other task restarts the shared `llama-server` mid-request. However, `transcribe_asr` never acquires `LOCAL_LLM_TURN`, and `meeting_summarize` releases `_turn` right before awaiting `chat_long`.
- **Failure scenario:** While a local meeting summary is running in the background (or an AI-mode rewrite is running), you press the hotkey using Qwen3-ASR; `transcribe_asr` kills `llama-server` to boot the speech model, causing the concurrent summary or dictation rewrite HTTP request to fail mid-stream.
- **Suggested fix:** Acquire `LOCAL_LLM_TURN` in `transcribe_asr` (around startup + `/chat/completions`) and hold `_turn` across `chat_long` in `meeting_summarize` (or accept waiting until the active call finishes).
- **Confidence:** high

8. **Read-aloud wipes non-text clipboard items, races double-presses, and can drop Pause/Stop queued during synthesis**
- **Severity:** important
- **Location:** [src-tauri/src/system/tts.rs:88-105](../src-tauri/src/system/tts.rs#L88-L105), [src-tauri/src/system/tts.rs:108-161](../src-tauri/src/system/tts.rs#L108-L161), [src-tauri/src/system/tts.rs:219-220](../src-tauri/src/system/tts.rs#L219-L220), [src-tauri/src/system/tts.rs:334-363](../src-tauri/src/system/tts.rs#L334-L363)
- **Problem:** Unlike dictation pasting ([paste.rs:89](../src-tauri/src/system/paste.rs#L89)), read-aloud (`copy_selection`) only backs up `clipboard.get_text()` before calling `clipboard.clear()`. Also, `speaking` is set only *after* the 180 ms copy wait in `spawn_playback`, and `synth_and_play` checks only one `rx.try_recv()` right after `synthesize()`.
- **Failure scenario:** If you copied a screenshot or file before triggering read-aloud, that clipboard item is permanently lost; pressing the read-aloud hotkey twice within 180 ms spawns two overlapping playback threads instead of stopping; and clicking Pause then Stop while speech is synthesizing drops or delays commands.
- **Suggested fix:** Reuse `paste.rs`'s full-format clipboard backup/restore for `copy_selection`, guard `read_selection` with an atomic busy/synthesizing flag before spawning the copy thread, and drain all pending `rx.try_recv()` commands after `synthesize()` before starting audio output.
- **Confidence:** high

9. **Voice "Preview" plays with the wrong voice, and Settings hides all 900+ downloaded Hugging Face Piper voices**
- **Severity:** important
- **Location:** [src/components/dashboard/ModelStore.tsx:273-284](../src/components/dashboard/ModelStore.tsx#L273-L284), [src/components/dashboard/ModelStore.tsx:333-341](../src/components/dashboard/ModelStore.tsx#L333-L341), [src-tauri/src/system/tts.rs:165-182](../src-tauri/src/system/tts.rs#L165-L182), [src/components/dashboard/settings/catalog.tsx:601-645](../src/components/dashboard/settings/catalog.tsx#L601-L645)
- **Problem:** In `ModelStore`, `"Preview"` specifically appears on inactive downloaded voices and calls `ttsSpeakText(sample)` without specifying which voice to play, while `speak_text` always reads `cfg.tts_voice_id`. Meanwhile, `VoicePicker` and `PlaySample` in Settings only look in the built-in `TTS_MODELS` list.
- **Failure scenario:** You have an English voice active, download a French or Bangla Piper voice in the Model Store, and click `"Preview"` next to it before clicking `"Use"`; Silent Voice feeds the French/Bangla text through your active English voice (or fails with `"No voice downloaded"` if none is active yet), and when you later open Settings' voice dropdown, Hugging Face voices downloaded from the store do not appear there.
- **Suggested fix:** Add an optional `voice_id` parameter to `tts_speak_text` / `tts::speak_text` so `"Preview"` resolves the clicked card's voice, and include downloaded Hugging Face voices in Settings' `VoicePicker` and `PlaySample` lookup.
- **Confidence:** high

10. **Cloud STT offline fallback ignores Parakeet/Moonshine/SenseVoice/Qwen3-ASR, and Cloud STT ignores the `use_vocabulary` toggle**
- **Severity:** important
- **Location:** [src-tauri/src/transcription/whisper.rs:38](../src-tauri/src/transcription/whisper.rs#L38), [src-tauri/src/transcription/whisper.rs:48](../src-tauri/src/transcription/whisper.rs#L48), [src-tauri/src/transcription/whisper.rs:158](../src-tauri/src/transcription/whisper.rs#L158), [src-tauri/src/models/registry.rs:163-165](../src-tauri/src/models/registry.rs#L163-L165), [src-tauri/src/models/registry.rs:246-254](../src-tauri/src/models/registry.rs#L246-L254)
- **Problem:** When a Cloud STT request fails, line 48 only checks `registry::model_path(model_id).exists()`, which only matches flat `ggml-*.bin` Whisper files (`registry.rs:163-165`), missing directory-based local models (`sherpa_stt_installed`). Separately, line 38 passes `prompt_for(language, vocabulary)` to cloud transcription even when `use_vocabulary` is off (unlike local transcription at line 158).
- **Failure scenario:** A user with Parakeet or Moonshine downloaded switches to Cloud STT; when their internet drops or rate-limits hit, fallback never triggers and their dictation fails with an error instead of falling back offline. And turning off "Use custom vocabulary" has no effect on Cloud STT prompts.
- **Suggested fix:** Check `registry::model_path(model_id).exists() || registry::sherpa_stt_installed(model_id)` for cloud fallback, and gate line 38's prompt on `if use_vocabulary`.
- **Confidence:** high

11. **Re-detecting meeting speakers runs unlocked, risking overwritten transcripts on double-clicks or agent edits**
- **Severity:** important
- **Location:** [src-tauri/src/lib.rs:1067-1078](../src-tauri/src/lib.rs#L1067-L1078), [src-tauri/src/meeting_job.rs:344-424](../src-tauri/src/meeting_job.rs#L344-L424)
- **Problem:** `meeting_set_people` saves `t.others` inside `unless_running` and immediately spawns a detached thread calling `tell_speakers_apart`, which computes speaker turns and voiceprints unlocked before re-saving `t.lines`.
- **Failure scenario:** You change the speaker count on a meeting and then quickly change it again before the first pass finishes (or an MCP agent saves new transcript edits meanwhile); two `tell_speakers_apart` threads run concurrently, and the slower thread overwrites the newer speaker labels.
- **Suggested fix:** Track speaker re-labeling under a per-meeting job lock or generation token so only one run executes per meeting and stale results cannot overwrite newer ones.
- **Confidence:** high

12. **Stale background chunk failures can cancel a new dictation's chunking, and overlapping chunks share one `chunk.wav`**
- **Severity:** important
- **Location:** [src-tauri/src/audio/segmenter.rs:51](../src-tauri/src/audio/segmenter.rs#L51), [src-tauri/src/audio/segmenter.rs:84-94](../src-tauri/src/audio/segmenter.rs#L84-L94), [src-tauri/src/audio/segmenter.rs:221-223](../src-tauri/src/audio/segmenter.rs#L221-L223), [src-tauri/src/audio/segmenter.rs:266-271](../src-tauri/src/audio/segmenter.rs#L266-L271), [src-tauri/src/transcription/whisper.rs:26](../src-tauri/src/transcription/whisper.rs#L26)
- **Problem:** Unlike `commit()` ([segmenter.rs:86-88](../src-tauri/src/audio/segmenter.rs#L86-L88)), the error path at line 222 sets `seg.failed = true` without checking `is_current(generation)`. Additionally, `transcribe_chunk` writes `audio/chunk.wav` *before* `transcribe_dispatch` waits on `stt_gate`.
- **Failure scenario:** A chunk from Dictation #1 fails just after Dictation #2 starts and resets the segmenter, setting Dictation #2's `failed = true` so all of Dictation #2's background chunks are discarded; or if two chunk tasks overlap waiting on `stt_gate`, the second overwrites `chunk.wav` before the first reads it.
- **Suggested fix:** Check `seg.is_current(generation)` before setting `seg.failed`, and include a unique ID or generation in the chunk WAV filename (or delete/scope it under `stt_gate`).
- **Confidence:** high

13. **`Modes` editor "Test" button ignores a mode's custom cloud model (`api_model`)**
- **Severity:** important
- **Location:** [src/components/dashboard/Modes.tsx:314-320](../src/components/dashboard/Modes.tsx#L314-L320) (compare [src/components/dashboard/Modes.tsx:52](../src/components/dashboard/Modes.tsx#L52))
- **Problem:** Inside the mode editor, `runTest` sends `provider.model` instead of `mode.api_model || provider.model`, even though the card's `runPreview` and live dictation both honor `mode.api_model`.
- **Failure scenario:** You set a custom per-mode cloud model (e.g., a faster model for "Quick Reply") and click `"Test"` in the editor to tune your prompt; the test silently hits the provider's default model instead, misleading you about speed and formatting.
- **Suggested fix:** Pass `mode.api_model || provider.model` to `apiGenerate` in `Editor.runTest`.
- **Confidence:** high

14. **GECToR cache ignores sensitivity changes and uses a panic-prone lock**
- **Severity:** minor
- **Location:** [src-tauri/src/gector.rs:165](../src-tauri/src/gector.rs#L165), [src-tauri/src/gector.rs:210-214](../src-tauri/src/gector.rs#L210-L214), [src-tauri/src/gector.rs:621-627](../src-tauri/src/gector.rs#L621-L627)
- **Problem:** `CACHE` is keyed only by `sentence_text` rather than `(sensitivity, sentence_text)` (and calls `.lock().unwrap()`).
- **Failure scenario:** You change `gector_sensitivity` from `"balanced"` to `"relaxed"` or `"aggressive"` in Settings to test fewer/more grammar squiggles on text you just typed; Silent Voice keeps showing the old cached squiggles for up to 256 new sentences.
- **Suggested fix:** Key `CACHE` on `(sensitivity.to_string(), sentence_text)` (or clear `CACHE` when behavior settings change) and handle poisoned lock errors gracefully.
- **Confidence:** high

15. **Cancelling an in-app update leaves the sidebar stuck on "Updating…" until the full download finishes**
- **Severity:** minor
- **Location:** [src/stores/updateStore.ts:43](../src/stores/updateStore.ts#L43), [src/stores/updateStore.ts:53-74](../src/stores/updateStore.ts#L53-L74), [src/stores/updateStore.ts:82-84](../src/stores/updateStore.ts#L82-L84)
- **Problem:** `cancel()` only flips `cancelRequested = true`; it does not abort `await update.download(...)` or immediately reset `installing`.
- **Failure scenario:** You start an update on a slow connection and click Cancel; the sidebar button stays stuck on `"Updating…"` for the rest of the installer download until `download()` finishes and checks `cancelRequested`.
- **Suggested fix:** Immediately reset `{ installing: false, progress: -1 }` on cancel (with a generation/request guard so the finished `download()` callback doesn't touch state or call `install()`), and call `update.close()` if possible to drop the transfer.
- **Confidence:** high

16. **Floating pill resizes itself to `58×22` on load and resizes the WebView2 window whenever TTS starts or stops**
- **Severity:** minor
- **Location:** [src/components/overlay/OverlayApp.tsx:22-24](../src/components/overlay/OverlayApp.tsx#L22-L24), [src/components/overlay/OverlayApp.tsx:85-89](../src/components/overlay/OverlayApp.tsx#L85-L89), [src-tauri/src/system/overlay.rs:17-18](../src-tauri/src/system/overlay.rs#L17-L18), [src-tauri/src/system/overlay.rs:203-237](../src-tauri/src/system/overlay.rs#L203-L237)
- **Problem:** [overlay.rs:17-18](../src-tauri/src/system/overlay.rs#L17-L18) creates the pill at `68×22` and notes that only the right-click menu should resize the WebView2 window, yet `OverlayApp.tsx` sets `PILL = { w: 58, h: 22 }` and calls `setOverlaySize` both on startup and whenever TTS playback switches between idle and speaking (`TTS_BAR = { w: 132, h: 30 }`).
- **Failure scenario:** Every launch shrinks the pill from `68×22` to `58×22` on first render, and toggling TTS speaking resizes the opaque WebView2 window up and down (risking WebView2 flicker and center rounding drift).
- **Suggested fix:** Match `PILL` to `68×22` in `OverlayApp.tsx` (so mount is a no-op) and ensure resize behavior aligns with the `overlay.rs` fixed-size contract unless the right-click/TTS controls explicitly require a snap.
- **Confidence:** high

17. **Cancelling paused `speakers` or `qwen3-asr` downloads leaves orphaned `.part` files on disk**
- **Severity:** minor
- **Location:** [src-tauri/src/models/downloader.rs:298-306](../src-tauri/src/models/downloader.rs#L298-L306), [src-tauri/src/models/downloader.rs:350-362](../src-tauri/src/models/downloader.rs#L350-L362), [src-tauri/src/models/downloader.rs:463-488](../src-tauri/src/models/downloader.rs#L463-L488), [src-tauri/src/models/registry.rs:313-315](../src-tauri/src/models/registry.rs#L313-L315)
- **Problem:** `download_diarize_model` downloads `.part` files inside `models/speakers/`, and `download_llama_asr` downloads `.part` files inside `models/<model_id>/`, whereas `clean_part_and_emit_cancelled` only sweeps `vad`, `coedit`, `gector`, and top-level files.
- **Failure scenario:** You pause a speaker-model or Qwen3-ASR download in Notetaker/Model Store and then cancel it; the partial `.part` files remain inside `models/speakers/` or `models/<model_id>/` taking up disk space.
- **Suggested fix:** Include `registry::diarize_dir()` for `"speakers"` and `registry::stt_model_dir(model_id)` when scanning for `.part` files in `clean_part_and_emit_cancelled`.
- **Confidence:** high

18. **`whisper-server` startup waits the full 120 seconds even if the server process crashes immediately**
- **Severity:** minor
- **Location:** [src-tauri/src/transcription/server.rs:133-146](../src-tauri/src/transcription/server.rs#L133-L146)
- **Problem:** `wait_ready` polls `http://127.0.0.1:{WHISPER_PORT}/` for up to 120 seconds without checking if the spawned `whisper-server` child process has already exited.
- **Failure scenario:** If `whisper-server` crashes on startup (missing DLL or bad GPU flag), dictation waits a full 2 minutes timing out before falling back to the one-shot CLI.
- **Suggested fix:** Pass or poll the child handle (`try_wait()`) inside `wait_ready` so an early process exit returns an error right away.
- **Confidence:** high

19. **Inline grammar popup clips off the right screen edge and flips upside down on upper monitors**
- **Severity:** minor
- **Location:** [src-tauri/src/system/squiggle.rs:1068-1072](../src-tauri/src/system/squiggle.rs#L1068-L1072), [src-tauri/src/system/squiggle.rs:1214-1218](../src-tauri/src/system/squiggle.rs#L1214-L1218)
- **Problem:** Both popup placement paths set `x = info.x` without clamping against the right edge of the active monitor work area, and flip `y` whenever `y < 0`.
- **Failure scenario:** If an underlined word sits near the right edge of a screen, the right side of the suggestion popup is cut off off-screen; on a multi-monitor layout where a secondary display sits above the primary display (`y < 0` virtual coordinates), the popup flips below the text unnecessarily.
- **Suggested fix:** Query the active monitor's `MONITORINFO.rcWork` via `MonitorFromPoint` and clamp `x` to `[rcWork.left, rcWork.right - POPUP_W]` and flip `y` against `rcWork.top` instead of `0`.
- **Confidence:** high

20. **Linux AT-SPI inline fix truncates non-ASCII replacements by passing char count as byte length**
- **Severity:** minor
- **Location:** [src-tauri/src/system/atspi.rs:100](../src-tauri/src/system/atspi.rs#L100), [src-tauri/src/system/atspi.rs:601-607](../src-tauri/src/system/atspi.rs#L601-L607)
- **Problem:** `atspi_editable_text_insert_text` expects a UTF-8 byte count for its length argument, but `atspi.rs:605` passes `replacement.chars().count() as c_int`.
- **Failure scenario:** Applying an inline fix on Linux whose replacement contains curly quotes, em-dashes, or accented letters (e.g. `"café"`, `"I’m"`) truncates the end of the inserted word.
- **Suggested fix:** Pass `replacement.len() as c_int` (UTF-8 byte length) instead of `.chars().count()`.
- **Confidence:** high

21. **Meeting-audio clipboard helper leaks `HGLOBAL` memory handles on early error returns**
- **Severity:** minor
- **Location:** [src-tauri/src/system/clipboard_file.rs:56](../src-tauri/src/system/clipboard_file.rs#L56), [src-tauri/src/system/clipboard_file.rs:70](../src-tauri/src/system/clipboard_file.rs#L70), [src-tauri/src/system/clipboard_file.rs:85-87](../src-tauri/src/system/clipboard_file.rs#L85-L87), [src-tauri/src/system/clipboard_file.rs:105](../src-tauri/src/system/clipboard_file.rs#L105)
- **Problem:** If reading the WAV file, checking metadata, or allocating a subsequent `GlobalAlloc` block fails with `?`, earlier allocated `HGLOBAL` blocks (`h_drop`, `h_fgd`, `h_contents`) are dropped without `GlobalFree`.
- **Failure scenario:** If a recording's WAV file disappears or cannot be read mid-copy, `h_drop` and `h_fgd` stay leaked in process heap memory.
- **Suggested fix:** Perform file metadata/read checks before allocating `HGLOBAL`s and wrap each `HGLOBAL` in a small RAII guard that calls `GlobalFree` until handed off to `SetClipboardData`.
- **Confidence:** high

22. **CoEdIT decoder panics on `NaN` logits, and non-ASCII text-replacement snippets can panic on mismatched case lengths**
- **Severity:** minor
- **Location:** [src-tauri/src/coedit.rs:285-290](../src-tauri/src/coedit.rs#L285-L290), [src-tauri/src/system/hotkey.rs:137-143](../src-tauri/src/system/hotkey.rs#L137-L143), [src-tauri/src/system/hotkey.rs:165-169](../src-tauri/src/system/hotkey.rs#L165-L169)
- **Problem:** In [coedit.rs:288](../src-tauri/src/coedit.rs#L288), `.partial_cmp(b.1).unwrap()` panics on `NaN` logits (caught by callers' thread boundaries, dropping the rewrite). In [hotkey.rs:165](../src-tauri/src/system/hotkey.rs#L165), `after = idx + needle.len()` uses `needle.len()` instead of `need_lower.len()`, assuming identical byte lengths when `hay_lower.len() == haystack.len()`.
- **Failure scenario:** If a user defines a snippet with non-ASCII symbols whose lowercase byte length differs (e.g. `"Ω"`) inside dictated text that combines expanding and shrinking lowercase chars (`"İ"` + `"Ω"`), `haystack[after..]` slices past the string length or inside a UTF-8 character and panics the dictation task before pasting.
- **Suggested fix:** Use `.total_cmp` (or `.unwrap_or(Ordering::Equal)`) in [coedit.rs:288](../src-tauri/src/coedit.rs#L288), and check `need_lower.len() == needle.len()` (falling back to plain replace if not) or compute char-based offsets in `replace_case_insensitive`.
- **Confidence:** high

#### Clean Areas
- **Webview XSS, model downloads, and API key handling** look solid: [SimpleMarkdown.tsx](../src/components/dashboard/hf/SimpleMarkdown.tsx) escapes HTML before formatting and strips link/image URLs rather than emitting URL attributes; [downloader.rs](../src-tauri/src/models/downloader.rs#L41-L66) checks IDs and tar archive entry paths against traversal (`safe_id`, `rel_is_safe`); and API keys only flow into `bearer_auth` headers and are never written to logs.
- **Local MCP stdio server (`silent-voice --mcp`) and audio DSP/recording modules** (`mcp.rs`, `capture.rs`, `decode.rs`, `echo.rs`, `gate.rs`, `vad.rs`, `live.rs`, `longform.rs`) look well-bounded: `mcp.rs` validates meeting IDs, enforces size/line limits, and keeps protocol stdout clean.

---

#### Runtime Log Review

Reviewed both [silent-voice.old.log](file:///C:/Users/Zaid%20Hossain/AppData/Roaming/SilentVoice/logs/silent-voice.old.log) (`29,295` lines, `2,097,200` bytes; `29,282` `INFO`, `13` `ERROR`, `0` `WARN`, `0` unparsed; `82` startups across `v0.1.14` ×58, `v0.2.0` ×20, `v0.3.0` ×4; `62` `tray and overlay ready` lines because older `v0.1.14` builds before line 9514 didn't log it, plus 1 `v0.2.0` startup at line 27475 running MCP/background checks) and [silent-voice.log](file:///C:/Users/Zaid%20Hossain/AppData/Roaming/SilentVoice/logs/silent-voice.log) (`5,106` lines, `438,982` bytes; `5,094` `INFO`, `12` `ERROR`, `0` `WARN`, `0` unparsed; `50` startups across `v0.3.0` ×49, `v0.2.0` ×1; `50/50` reached `tray and overlay ready`).

1. **Inline grammar fixes fail to confirm selection on short 2-character boxes**
- **Log line pattern:** `[ERROR] inline_check: fix failed: the selection never landed on the text to fix` (immediately after `fix request:` on 2-character words like `"Ok"`/`"ok"` -> `"OK"`/`"Okay"`/`"okay"` in Chromium `pid 2712`, while `"nam" -> "Nam"` on the same box succeeded)
- **How often it happens:** `11` times in `silent-voice.log` (lines `4081–4156`), out of `23` `fix request:` attempts (`21` `fix applied:` successes across single clicks and 3 `fix all` batches of `3/3`, `4/4`, `4/4`); `0` errors in `.old.log` (`36` fix requests before confirmation logging was added).
- **Likely code cause:** [src-tauri/src/system/inline_check.rs:475-476](../src-tauri/src/system/inline_check.rs#L475-L476) and [inline_check.rs:1326-1371](../src-tauri/src/system/inline_check.rs#L1326-L1371) (Chromium UIA selection did not match the target range within the retry window; `HEAD` later added rich-text matching and diagnostic selection logging in commit `939e8d4`, and pure-insertion cases also hit Finding 3 above).
- **User-visible effect:** Clicking the suggested fix in the grammar popup fails and leaves the word untouched.

2. **Dictation blocked or unverified at paste (`copied` fallback)**
- **Log line pattern:**
  - `[ERROR] copied: Protected field detected — text copied to clipboard (press Ctrl+V to paste it).` (paired with `secure=true pasted_ok=false` in `shellhost.exe`)
  - `[ERROR] copied: Couldn't confirm the text landed here — it's on your clipboard (press Ctrl+V).` (after `paste: verify: missing`; twice in `silent-voice.exe` itself and once in `chrome.exe`)
  - `[ERROR] copied: The active window changed before pasting — text copied to clipboard (press Ctrl+V to paste it).` (paired with `window_changed=true pasted_ok=false` in `claude.exe` after a `4183ms` dictation)
- **How often it happens:** `8` errors total (`4` protected-field and `3` unconfirmed-paste in `.old.log`; `1` window-changed in `.log`). Across all `589` paste verifications logged, `573` confirmed `landed`, `13` were `unknown`, and `3` were `missing`.
- **Likely code cause:** [src-tauri/src/system/hotkey.rs:787-808](../src-tauri/src/system/hotkey.rs#L787-L808) and [hotkey.rs:1277-1297](../src-tauri/src/system/hotkey.rs#L1277-L1297).
- **User-visible effect:** Dictated text does not appear automatically in the app (especially when focus shifts during multi-second STT processing or on secure/non-editable controls), forcing the user to paste manually with `Ctrl+V`.

3. **Empty Sherpa speech segments dropping words on longer clips**
- **Log line pattern:** `[ERROR] sherpa_stt: segment [...] transcribed empty — words may be lost` (with nearby `[INFO] sherpa_stt: recovered an empty segment via padded retry`)
- **How often it happens:** `5` unrecovered errors in `silent-voice.old.log` (lines `5934, 8806, 9159, 13405, 20082`), plus `4` additional segments recovered via padded retry (`0` in `silent-voice.log`).
- **Likely code cause:** [src-tauri/src/system/sherpa_stt.rs:764-780](../src-tauri/src/system/sherpa_stt.rs#L764-L780) (when a VAD-cut speech segment transcribes to empty text even after retrying with up to 1 second of lead-in audio).
- **User-visible effect:** Whole spoken phrases from longer dictations are silently missing from the pasted transcript.

4. **Severe post-release STT latency spikes (up to 79.6 seconds)**
- **Log line pattern:** `[INFO] stt: tail: 22.00s audio, 76478ms decode, ratio 3.48` followed by `[INFO] stt: pipeline total: 79579ms from release to paste (chunked: true)`
- **How often it happens:** Across `595` timed dictations in both logs: `min = 29ms`, `p50 = 719ms`, `p90 = 2692ms`, `p95 = 4866ms`, `max = 79579ms` (with recent `v0.3.0` tail spikes around `4.0s–4.2s` at lines `4170, 4251, 4443, 4765` in `.log`).
- **Likely code cause:** [src-tauri/src/audio/segmenter.rs:236-255](../src-tauri/src/audio/segmenter.rs#L236-L255) and [src-tauri/src/system/hotkey.rs:1018-1100](../src-tauri/src/system/hotkey.rs#L1018-L1100) (when speech continues without a qualifying pause or CPU decode runs slower than real time, a multi-second tail builds up and runs after release).
- **User-visible effect:** The pill stays spinning in "processing" for 4–80 seconds after key release before pasting, making it much more likely that the user clicks another window and hits a `window_changed` clipboard fallback.

5. **Startup preloader repeatedly tries missing default `base.en` model**
- **Log line pattern:** `[INFO] stt: preload starting: model 'base.en', source 'local'` without any matching `preloaded model 'base.en'` completion
- **How often it happens:** `8` times (`4` in `.old.log`, `4` in `.log`), `0` completions (while `parakeet-tdt-0.6b-v2` started `76` / completed `74` in `.old.log` and started `44` / completed `42` in `.log`).
- **Likely code cause:** [src-tauri/src/lib.rs:139](../src-tauri/src/lib.rs#L139), [lib.rs:1788-1798](../src-tauri/src/lib.rs#L1788-L1798), and [src-tauri/src/transcription/whisper.rs:367-400](../src-tauri/src/transcription/whisper.rs#L367-L400) (`RuntimeConfig::default()` starts with `"base.en"`; if the 30 s config sync wait expires or Onboarding hasn't picked a model, preload skips without warming the user's downloaded model).
- **User-visible effect:** When startup falls through before settings sync completes, the active speech model remains cold until the first dictation, adding cold-load delay.

6. **High UIA polling churn, Chromium accessibility wakes, and multi-second lint/rewrite stalls**
- **Log line pattern:** `inline_check: cleared after 3 consecutive transient misses`, `-> GetText failed`, `woke accessibility in ... Chromium widget(s)` / `foreground changed: woke ... Chromium widget(s)`, `inline_check: timing: ... text read max 475.5ms; rect reads ... max 209.1ms`, and `lint: ... ready 10788ms` / `rewrites: 1 clarity suggestions in 8793ms, on screen 10396ms`
- **How often it happens:** `766` transient-miss clears (`644` `.old.log`, `122` `.log`), `15` transitions into `GetText failed` (`8` `.old.log`, `7` `.log`), `268` `"woke accessibility in"` + `220` `"foreground changed: woke"` entries in `.log`, and `431` timing summaries in `.log` with single UIA text reads reaching `475.5ms`, rect reads `209.1ms`, lint passes up to `10.8s`, and CoEdIT rewrites up to `8.8s`.
- **Likely code cause:** [src-tauri/src/system/inline_check.rs:597-615](../src-tauri/src/system/inline_check.rs#L597-L615), [chromium_a11y.rs:36-61](../src-tauri/src/system/chromium_a11y.rs#L36-L61), and heavy CPU inference in `proofread.rs` / `gector.rs` / `rewrites.rs`.
- **User-visible effect:** Squiggle underlines intermittently vanish and redraw on UIA read glitches, and grammar or clarity underlines can take 8–10+ seconds to appear after typing stops.

7. **MCP `get_meeting` queried non-existent ID `1`**
- **Log line pattern:** `[ERROR] mcp: get_meeting 1: No meeting with id 1. Call list_meetings for valid ids.`
- **How often it happens:** `1` time in `.old.log` (line `27481`, from test client `mcp-smoke`).
- **Likely code cause:** [src-tauri/src/mcp.rs](../src-tauri/src/mcp.rs) validation returning an error when an external client guesses ID `1` instead of a timestamp meeting ID.
- **User-visible effect:** None in the desktop UI; an external AI agent just needs to call `list_meetings` first.

---
