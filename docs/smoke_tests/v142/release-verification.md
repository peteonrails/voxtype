# v1.4.2 Release Verification

Verification checklist covering the new features and bug fixes introduced in `v1.4.2`.

## Automated Tests

```bash
cargo test --lib
cargo test --test v142_smoke
cargo test --test record_language_override --test osd_preview --test input_guard_pump
cargo test --features native-engine --lib transcribe::native::tests
cargo test --features parakeet --lib parakeet_streaming
cargo test --features cohere --lib cohere_fbank
```

## Runtime Smoke Checklist

### 1. Linux rtkit / `RLIMIT_RTPRIO=0` (#635)
Start the daemon and inspect its realtime priority limit:
```bash
grep "Max realtime priority" /proc/$(pgrep -f "voxtype.*daemon" | head -1)/limits
```
**Expected:** Both soft and hard limits are `0` (prevents kernel `RLIMIT_RTTIME` SIGKILL on aarch64/swap pressure).

### 2. `post_output_command` outcome env var (#825)
Configure `post_output_command = "echo VOXTYPE_OUTPUT=$VOXTYPE_OUTPUT >> /tmp/voxtype-hook.log"`, then run:
```bash
voxtype record start && sleep 0.5 && voxtype record cancel
tail -1 /tmp/voxtype-hook.log
```
**Expected:** `VOXTYPE_OUTPUT=cancelled` (and `done` / `empty` / `error` for those outcomes).

### 3. `voxtype learn` (#668 / #667)
Dictate a phrase, edit a misheard word, select the corrected text (or pipe via `--from-stdin`), and run:
```bash
voxtype learn --from-stdin <<< "corrected text"
```
**Expected:** Adds the learned replacement to `[text.replacements]` in `config.toml` while preserving existing comments.

### 4. Multi-engine `voxtype setup model --list` (#655)
```bash
voxtype setup model --list
```
**Expected:** Lists installed models grouped by engine (Whisper, Parakeet, Cohere, GGUF, etc.) rather than Whisper only.

### 5. Per-recording `--language` (#1118 / #484) and language modifier keys (#831 / #830)
```bash
voxtype record toggle --language de
```
**Expected:** Transcribes that single recording in German without changing the default configured language.

### 6. `min_hold_ms` + `TapLatch` (#718 / #767)
With both `[hotkey] double_tap_latch = true` and `min_hold_ms = 500`:
- **Expected:** Double-tapping latches recording on and stops cleanly on the next tap (`Released`, not `TooShort`).
- **Expected:** A single accidental short tap expires and discards without transcribing (`TooShort`).

### 7. Start-cue warm-up (#497 + #1120)
Leave the mic idle >5s so PipeWire suspends it, then start a recording.
**Expected:** Start beep, OSD, and `on_recording_start` notification wait until audio frames are flowing so the first word is not clipped.

### 8. Spoken punctuation & `strip_model_punctuation` (#966 / #617 / #964)
- With `[text] spoken_punctuation = true`: saying `"Hello world, full stop."` produces `"Hello world."` and `"get a quote for the job"` stays `"get a quote for the job"`.
- With `[text] strip_model_punctuation = true`: only spoken punctuation survives while `3.5` and `10:30` remain intact.

### 9. Output drivers & paste fallbacks (#534, #1081, #847, #823, #695, #770, #1205)
- Paste mode falls back through `wtype -> eitype -> dotool -> ydotool` (#823).
- Long Japanese/CJK `wtype` dictations stay uncorrupted (#695).
- `[output.auto_submit_apps]` overrides `auto_submit` per focused window (#770).
- Opt-in `portal` (#534), `fcitx5` (#1081), and `--features uinput` (#847) drivers work when configured in `driver_order`.

### 10. OSD & Compositor (#1201, #745, #807)
- On Omarchy glassy windows (GTK 4.22+), GTK4 OSD renders cleanly without a screen-tall backdrop-filter column (#1201).
- On GNOME/Mutter (no `wlr-layer-shell`), daemon logs one clear warning instead of crash-looping (#807).
- After a compositor restart, GTK4 OSD exits and the supervisor respawns it against the live Wayland socket (#745).

### 11. Whisper & Cohere quality fixes (#945, #969, #921, #1096)
- Eager-off Whisper recordings with trailing silence do not append `"Thank you."` (#945).
- `[whisper] gpu_required = true` refuses silent CPU fallback on VoxASR (#1096).
- ONNX Cohere German transcription uses true Slaney mel + centered STFT (#969).
