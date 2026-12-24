---
name: voxtype-setup
description: Configure Voxtype (push-to-talk voice-to-text for Linux) for the best speed, accuracy and battery life on the user's own hardware. Use when the user wants to set up, tune or speed up Voxtype, pick a transcription engine or model, enable GPU acceleration, cut idle memory or battery drain, or fix slow or inaccurate dictation. Triggers on "set up voxtype", "configure voxtype", "make voxtype faster", "which voxtype model should I use", "voxtype GPU", "voxtype on my laptop", "voxtype battery".
---

# Configuring Voxtype for this machine

Voxtype runs many engines, models and binary variants. The right choice depends
on four things: the languages the user speaks, the GPU, whether it is a laptop
on battery, and how much memory there is. Work in this order: look, ask, plan,
confirm, change, verify.

## Ground rules

- **Look before you touch anything.** Every command in step 1 is read-only.
- **Show the plan and get a yes before changing anything.** Commands that need
  `sudo` (`setup gpu`, `setup onnx`) swap system binaries, so name them
  explicitly when you ask. `setup npu` only edits the user's config and runs
  without `sudo`.
- **Back up the config first:** `cp ~/.config/voxtype/config.toml ~/.config/voxtype/config.toml.bak`
- **Change config with `voxtype config set <key> <value>`**, not by editing the
  file. It type-checks the value, keeps comments, and rejects keys this binary
  doesn't support. `voxtype config schema` lists every key it accepts.
- **Don't guess flags.** If a command here fails, run it with `--help`. The
  `--help` output is Voxtype's documentation.
- **Never pick an off-device engine without explicit opt-in.** Off-device
  engines include Voxtype Cloud (the hosted free tier), third-party cloud
  accounts (Deepgram, ElevenLabs, Soniox, AssemblyAI, xAI, and Remote Whisper
  presets such as Groq, OpenAI, Together, and Mistral), and remote Whisper
  pointing at a server outside this machine. Local engines and self-hosted
  remote Whisper on the local network keep audio under the user's control.
  For Voxtype Cloud, always preserve the consent step: show `voxtype cloud
  device-id` and get an explicit yes before running `voxtype cloud trial`.

## 1. Look

Run these and read the output:

```bash
voxtype --version
voxtype setup first-run --json # whether first-run setup is needed and the recommended local model
voxtype info variants          # CPU/GPU detected, installed variants, and a ★ recommendation
voxtype setup gpu --status     # active backend, every GPU, Vulkan runtime
voxtype info engines --json    # engines compiled into this binary, local/cloud location, credential status
voxtype info presets --json    # built-in Remote Whisper presets (groq, openai, together, mistral) and key status
voxtype info models            # downloadable and installed models per engine
voxtype keys status            # saved API keys and environment overrides across providers and presets
voxtype config get --json      # current effective settings
voxtype setup migrate --json   # upgrade offers for the current model (GGUF, Parakeet Ultra)
voxtype doctor                 # every check voxtype knows, with a Fix: line under each problem
```

`voxtype doctor` marks each line `✓` (fine), `!` (degraded) or `✗` (broken),
exits 1 when a check failed, and has `--json` for scripts. It only checks
features the config turns on. `voxtype setup check` prints the same report
under its old name and always exits 0.

And the hardware Voxtype doesn't report:

```bash
lscpu | grep -E '^(Model name|Core\(s\) per socket|Socket\(s\))'   # physical cores
free -h                                                                # memory
ls /sys/class/power_supply/ | grep -i '^BAT'                           # any output = laptop
```

The `★` lines in `voxtype info variants` are Voxtype's own recommendation for
this hardware. Start from them.

### Older installs are probably not optimal

Upgrading Voxtype never rewrites the user's `config.toml`, by design, so an
upgrade can't change how someone's dictation behaves. The catch is that a user
who installed an older version keeps that version's settings. Better defaults,
new engines, GPU paths and cleanup features reach new installs through the
config template, not existing users. Someone who has used Voxtype for a year
is probably missing things they would want.

So don't treat the existing config as a set of deliberate choices to protect.
Look for improvements and suggest them. Packages ship the current template at
`/etc/voxtype/config.toml`, and comparing against it shows what an older
config lacks:

```bash
voxtype --config /etc/voxtype/config.toml config get --json   # current template
voxtype config get --json                                     # this user
```

Two keys in that file are not what `voxtype setup` writes for a new user, so
don't read them as recommendations: it sets `output.paste_keys` to
`shift+insert` (a new user config leaves the key out, which means `auto`, see
step 6), and it leaves `meeting.enabled` off (a new user config turns it on).

Most differences are personal choices: hotkey, engine, language, OSD style,
output mode. Leave those alone unless the user wants to revisit them. What is
worth raising:

- **Settings the template now turns on**, such as `vad.enabled` (skips
  transcribing silence and stops Whisper inventing text when the key is
  pressed by accident), `text.filter_filler_words`, `text.format_numbers` and
  `text.repair_sentence_breaks`. With `vad.enabled` on and no `vad.backend`
  in the file, the backend is `auto`: the Whisper engine then wants the Silero
  model (`voxtype setup vad`) and falls back to Energy VAD without it. The
  template sets `vad.backend` to `energy`, which needs no model
- **Meeting mode**, which stays off on an upgraded install until the user
  turns it on (`voxtype config set meeting.enabled true`, then a restart).
  Ask whether they record calls before suggesting it
- **Model upgrade offers**: `voxtype setup migrate` lists them for the
  configured model
- **An OSD frontend pinned explicitly** (`gtk4` or `native`) when `auto`
  would pick a better one: `voxtype setup osd --status` says so
- **An ONNX engine or model** that has a Whisper or GGUF alternative, since
  2.0 removes ONNX Runtime
- **Settings tuned around an old bug or an old machine**, for example a
  thread count from a previous CPU, or a short `audio.max_duration_secs`

Present them as a short list: what each change does and why it helps. Apply
only the ones the user picks. If `/etc/voxtype/config.toml` is missing (a
manual or source install), compare against the recommendations in this skill
instead.

## 2. Ask

Ask only what the output can't tell you:

1. Which languages do you dictate in?
2. On a laptop: is battery life or speed the priority?
3. Do you want dictation to stay strictly on this machine, or are you open to
   sending audio off-device? Off-device options fall into three groups:
   - **Voxtype Cloud (Hosted free tier):** 160 minutes of audio a month, no
     account or API key, audio transcribed and discarded.
   - **Your own cloud account:** Deepgram, ElevenLabs, Soniox, AssemblyAI,
     xAI, or a Remote Whisper preset (Groq, OpenAI, Together, Mistral) billed
     to your own API key.
   - **Self-hosted remote Whisper:** your own OpenAI-compatible or
     `whisper-server` endpoint.
   (Default: local only.)
4. Do you want words to appear while you are still speaking (streaming), or
   only after you release the key?
5. Where do you dictate most: terminals, chat apps or AI agents, editors,
   remote desktop sessions? Is your keyboard layout something other than US?

Questions 1 to 4 drive the hardware setup in steps 3 to 5. Question 5 drives
the output settings in step 6, which come after the basics work.

## 3. Plan

### Engine and model

| Situation | Engine and model |
|-----------|------------------|
| English, or one of the 25 European languages Parakeet covers | Parakeet in GGUF format. If `voxtype setup migrate` offers `parakeet-ultra` or `format-gguf`, take it, since that is the supported path forward |
| Any other language, or a mix that includes one | Whisper `large-v3-turbo` on a GPU, `small` on CPU only |
| English only, CPU only, and responsiveness matters most | Whisper `base.en` or `small.en` |
| Chinese, Japanese, Korean, Cantonese | Whisper `large-v3-turbo`, or the smaller and faster `SenseVoiceSmall-Q8_0.gguf` or a `Qwen3-ASR` GGUF model under the `gguf` engine, when `voxtype info models` lists them for this binary |
| A language nothing else covers | Whisper first. A `Qwen3-ASR` GGUF model covers about 30 languages. Omnilingual covers the most, but it runs on ONNX Runtime (see below) |
| Long recordings (meetings, files over a few minutes) | Parakeet. It splits long audio into windows. Whisper on very long files can get stuck repeating a sentence. Meetings use the dictation engine and model unless `voxtype meeting start --engine` or `--model` picks another for that meeting |

If the user dictates in one language only and the plan uses a model that
handles several and detects them automatically (Parakeet v3 or `parakeet-ultra`,
Whisper with `language = "auto"`, SenseVoice, Dolphin, Omnilingual, Soniox),
record that language for text cleanup:
`voxtype config set text.language en`. It is not passed to the engine and does
not change transcription. It tells cleanup that depends on the language what
it is reading, which is what lets the English-only `text.lard_disfluency` stage
run with such a model. Skip it for an English-only model (`base.en`,
`parakeet-tdt-0.6b-v2`) or when the engine's own `language` is already set:
both answer the question on their own. Leave it on `auto` for a user who
switches languages.

Voxtype 2.0 removes ONNX Runtime. Prefer Whisper and GGUF models (the `.gguf`
names in `voxtype info models`) over the ONNX model directories for anything you
set up now, so it keeps working after the upgrade. If an ONNX-only engine is the
best fit for the user's language, say so and let them choose.

### Acceleration

| GPU | What to do |
|-----|------------|
| AMD, Intel, or NVIDIA, for Whisper | `sudo voxtype setup gpu --enable`, which selects the Vulkan build |
| Any GPU, for a GGUF model | `voxtype config set <engine>.gguf_backend vulkan` (for example `parakeet.gguf_backend`). Only some installed variants ship a Vulkan-capable GGUF worker, so run `voxtype config validate-selection` afterwards and fall back to `auto` if it fails |
| No GPU | Stay on CPU, set threads to the physical core count (below) |
| Intel Core Ultra with an NPU | `voxtype setup npu --status`, then `--enable` if it reports a usable NPU |
| Two GPUs (an iGPU plus a discrete card) | `voxtype setup gpu --status` explains how to choose the device |

### CPU threads

Set threads to the **physical** core count from `lscpu` (cores per socket times
sockets), not the hyperthread count, for the engine in use:

```bash
voxtype config set whisper.threads 8      # or parakeet.threads, cohere.threads, gguf.threads
```

### Laptops and memory

On battery, or with little free RAM or VRAM, load the model only while
transcribing. Each recording then starts a little later, but nothing sits in
memory between dictations:

```bash
voxtype config set whisper.on_demand_loading true   # or <engine>.on_demand_loading
```

This also applies to meetings. With the model kept loaded, a meeting starts on
dictation's loaded model at once. With on-demand loading, each meeting loads
its own copy when it starts, so its first lines arrive a little later.

On a laptop with a discrete GPU using Whisper, also run
`voxtype config set whisper.gpu_isolation true`. Transcription then runs in a
subprocess that exits afterwards, so the discrete GPU can power down between
dictations. It costs almost nothing in latency. On a desktop, leave both off for the fastest
response.

### Hotkey

Compositor keybindings need no special permissions and are the recommended
setup: bind a key to `voxtype record start` and its release to
`voxtype record stop`, or one key to `voxtype record toggle`, then turn the
built-in hotkey off with `voxtype config set hotkey.enabled false`. On
Hyprland, Sway and River, `voxtype setup compositor <hyprland|sway|river>`
adds the config that stops held modifier keys from interfering with typed
text. Run it with `--help` first.

The built-in evdev hotkey works everywhere but needs the user in the `input`
group. If it is on and voxtype can't open a keyboard, a notification titled
"Voxtype: built-in hotkey unavailable" says so once. For a user on compositor
keybindings the fix is `hotkey.enabled false`, not the `input` group.

## 4. Change

After the user approves the plan:

1. Back up `config.toml`.
2. **Keep Local and Cloud setups separate.** Voxtype stores both a Local setup
   (`dictation.local_engine`) and a Cloud setup (`dictation.cloud_engine`),
   while `dictation.source` (`local` or `cloud`) chooses which one plain
   dictation uses. Editing one side does not switch to it until you change
   `dictation.source`.
   - **First run:** if `voxtype setup first-run --json` reports
     `needs_choice: true`, either download the recommended local model with
     `voxtype setup first-run --download` or set up a cloud provider and switch
     `dictation.source` to `cloud`.
   - **Local model:** download with `voxtype setup --download --model <name>`
     (downloading does not select it), then select with
     `voxtype config select-model <engine> <model>`. Add `--keep-source` when
     preparing the Local side while `dictation.source` is `cloud` so you do not
     flip the active source. Or accept a migrate offer with
     `voxtype setup migrate --accept <offer>`, which downloads, verifies and
     switches in one step.
   - **Your own cloud provider or preset:** save the API key via stdin (never
     on a command line or in `config.toml`) with `voxtype keys set <id>` where
     `<id>` is an engine (`deepgram`, `elevenlabs`, `soniox`, `assemblyai`,
     `xai`) or a Remote Whisper preset (`groq`, `openai`, `together`,
     `mistral`, `custom`). Verify with `voxtype keys check <id>` or
     `voxtype keys status`, and remove with `voxtype keys remove <id>`.
   - **Voxtype Cloud (Hosted free tier):** run `voxtype cloud device-id` and
     show the disclosure to the user first. Only after explicit confirmation,
     run `voxtype cloud trial` (or `voxtype cloud trial --no-activate` to set
     up the Cloud side without switching away from Local). Never run
     `voxtype keys set voxtype-cloud`.
   - **Profiles:** a profile under `[profiles.<name>]` can set `engine =
     "local"`, `engine = "cloud"`, or a specific engine name so a second
     shortcut uses the other setup without changing plain dictation.
3. Apply the acceleration, threads and memory settings from the plan.
4. Check the selection before restarting: `voxtype config validate-selection`
5. Restart the daemon: `systemctl --user restart voxtype`

## 5. Verify

1. Ask the user to dictate one sentence. Acceleration can't be confirmed until
   a model has loaded.
2. Run `voxtype info accel`. It should report the backend you planned. For a
   GGUF model that is the `<engine>.gguf_backend` the worker bound (for
   example `vulkan`) and its device, not the binary variant.
3. Run `voxtype status --format json --extended` to confirm the engine and model.
4. If anything is off, run `voxtype doctor` again before reading logs. It
   names the problem and the fix. Since 1.3.0 the daemon also shows a desktop
   notification when the microphone, the model, the output tools, VAD, the
   OSD, a post-process command or the GPU fails, and one grouped notification
   at startup. Read those to the user: each says what to run.
5. If the daemon fails to start, read `journalctl --user -u voxtype -n 50`. If
   that prints nothing, the user journal has no entries for the daemon: use
   `journalctl _SYSTEMD_USER_UNIT=voxtype.service -n 50`. To undo everything,
   restore `config.toml.bak` and restart.

The log does not contain what the user said. A dictation is logged as
`Transcribed 29 chars (whisper engine)`. To see the words when chasing a
recognition problem, run the daemon with `-v` and tell the user that the log
then holds every dictation until they turn it off again.

Report what you changed, why each choice fits this machine, and the command to
undo it.

## 6. Beyond the basics

Once dictation works and is fast, go through these with the user. Each one is
optional. Explain the trade-off, recommend one, and let them choose. Every
`output.*` setting needs a daemon restart to take effect.

### How text reaches the cursor: type or paste

`voxtype config get output.mode` shows the current mode.

| Mode | What it does | Good for | Costs |
|------|--------------|----------|-------|
| `type` | Simulates keystrokes, character by character | Apps that block pasting, keeping the clipboard untouched, CJK text through `wtype` | Slower for long text. Can produce wrong characters on non-US layouts unless the driver knows the layout |
| `paste` | Copies to the clipboard, then sends the paste keystroke | Long dictations, non-US layouts (no layout mapping involved), apps where typing is slow | Overwrites the clipboard unless `output.restore_clipboard` is on. The paste keystroke has to match the app |
| `clipboard` | Copies only, the user pastes | Anything where typing into the focused window is unwanted | One extra keystroke every time |
| `file` | Appends or writes to `output.file_path` | Logging dictation somewhere instead of typing it | Nothing reaches the cursor |

Settings that matter for each:

- **Paste in terminals.** Many terminals don't paste on `ctrl+v`. With
  `output.paste_keys` set to `auto` (the default when the key is absent),
  paste mode sends `ctrl+v` to GUI apps and `output.paste_keys_terminal`
  (default `ctrl+shift+v`) to terminals on Hyprland, Sway and niri. On other
  desktops `auto` sends `ctrl+v` everywhere, so a user who dictates into
  terminals there needs `output.paste_keys` set to `ctrl+shift+v`, or to
  `shift+insert` if their terminals paste the clipboard with it (Omarchy's
  do. Stock Ghostty, Kitty, Alacritty, foot and WezTerm paste the primary
  selection instead). A config that already sets `paste_keys` explicitly keeps
  sending that keystroke everywhere. `voxtype config set output.paste_keys auto`
  switches it to the per-window choice.
- **Keep the clipboard.** `voxtype config set output.restore_clipboard true`
  puts the previous clipboard back after pasting.
- **Typing on a non-US layout.** Set the layout for the driver in use, for
  example `voxtype config set output.dotool_xkb_layout de`. Without it, a German
  layout gets `y` and `z` swapped. Paste mode avoids the problem entirely.
- **Typing driver order.** `wtype` (wlroots compositors such as Hyprland and
  Sway, best Unicode), `eitype` (GNOME, KDE), `dotool`, `ydotool`. The order is
  `driver_order` under `[output]` in `config.toml`. For remote desktop clients
  such as `xfreerdp`, put `ydotool` first, because `wtype`'s keycodes don't
  match the remote session.
- **Chat apps and AI agents.** `output.shift_enter_newlines true` types line
  breaks as Shift+Enter so a multi-line dictation doesn't send early.
  `output.auto_submit true` presses Return after the text, which is handy when
  dictating prompts to an agent and risky everywhere else.

### The post-process command

`output.post_process.command` is a shell command that receives every finished
transcription on stdin. Whatever it prints on stdout is what gets typed. It is
Voxtype's general-purpose hook, and it is worth explaining to the user even if
they don't want it today, because it is usually the answer when they later ask
for something Voxtype doesn't do on its own:

- **Cleanup or rewriting with a local LLM**, for example
  `ollama run llama3.2:1b 'Clean up this transcription. Output only the cleaned text:'`
- **Translation** into another language before typing
- **Domain vocabulary**: fixing medical, legal or product terms the model gets
  wrong, with `sed` or a small script
- **Logging or side effects**: saving a copy of everything dictated, or sending
  it somewhere else as well (see history below)

What to tell the user about it:

- It adds latency. `sed` is instant, a local LLM takes seconds. Raise
  `output.post_process.timeout_ms` for an LLM (30000 to 60000).
- If the command fails, times out or prints nothing, the original
  transcription is typed instead, so a broken command never loses dictation.
- It does not run when streaming is enabled, unless
  `[output] streaming_commit = "on_stop"`.
- Use instruct or chat models, not reasoning models, which print their
  thinking into the output.
- A failing command is no longer silent: a notification names the failure
  (not found, exit code, timeout, empty output) after the text is delivered.
- It also runs on every line of a meeting transcript, so a slow command slows
  meetings and a logging command logs calls.
- `[profiles.<name>]` sections can hold different commands. With the built-in
  hotkey a profile is chosen by holding a modifier. With compositor
  keybindings, bind `voxtype record start --profile <name>`.
  `docs/CONFIGURATION.md` covers profiles.
- Check the built-in `[text]` options before reaching for an LLM:
  `text.filter_filler_words`, `text.spoken_punctuation` and
  `text.replacements.<spoken> <written>` handle the common cases with no latency.
  For English, `text.lard_disfluency` removes fillers and false starts with a
  small trained model: install it with `voxtype setup lard` (a 64 KB download,
  licensed CC BY-SA 4.0), turn the key on and restart. It needs an explicit
  English engine language, and `voxtype doctor` says when it is on but not
  running.

### Dictation history (on and off)

Check the installed executable before choosing the built-in history or a legacy
workaround. Inspect the exact `history.enabled` and `history.paused` keys in
`voxtype config schema --json`, and check `voxtype history --help`. A mention of
history in a description is not proof that those settings are supported.

```bash
voxtype config schema --json
voxtype history --help
```

When those keys and the command exist, use the built-in feature and skip the
legacy logger below. Ask before enabling it for an upgrading user: old configs
stay off, while newly generated configs turn it on. Explain that the files
contain dictated text, including failed and cancelled results, and are not
encrypted by Voxtype.

```bash
voxtype history enable --json
voxtype history status --json
voxtype history pause --json       # before anything sensitive
voxtype history resume --json
voxtype history disable --json     # keeps existing files
```

These changes apply without a manual restart, unless a daemon flag or environment
override takes precedence. The files live under the XDG data directory, normally
`~/.local/share/voxtype/history/YYYY-MM-DD.jsonl`, with older days compressed as
`.jsonl.gz`. Retention is 30 days; `history.retention_days = 0` keeps everything.
Common password managers are excluded by `history.exclude_apps`. Focus detection
supports Hyprland, Sway/i3 and niri; on other desktops or a failed lookup the app
is unknown and exclusions cannot apply. Pause instead of trusting exclusions in
those cases. Window titles require explicit `history.record_window_title = true`.

Two things voxtype keeps on its own are not history, and both are on by
default since 1.3.0:

- `audio.keep_failed_recordings`: when a transcription fails, the recording is
  saved to `~/.local/state/voxtype/failed-audio/` (the 20 newest, readable only
  by the user) so `voxtype transcribe <file>` can retry it.
- `output.keep_undelivered_text`: text that could be neither typed nor copied
  is saved to `~/.local/state/voxtype/undelivered/` (the 200 newest).

A user who wants nothing written to disk turns both off with
`voxtype config set audio.keep_failed_recordings false` and
`voxtype config set output.keep_undelivered_text false`. Files saved earlier
stay until they are deleted.

Only for an older executable without the built-in history command, the
post-process logger below is a legacy workaround. It does not honor history
pause or app exclusions and does not capture failed or cancelled dictations.
Ask first and explain that its separate log contains dictated text, including
anything sensitive. The command also runs on meeting transcripts, so with
meeting mode in use the log gets every line of every recorded call, including
what other people said. Do not combine it with built-in history. Remove the legacy
post-process hook when upgrading, preserving any unrelated cleanup command;
enabling or pausing built-in history cannot control this separate logger.

To turn it on, install this script as `~/.local/bin/voxtype-history`:

```sh
#!/bin/sh
# Voxtype post-process command: log each transcription, pass it through unchanged.
umask 077
log="${VOXTYPE_HISTORY_FILE:-$HOME/.local/share/voxtype/history.tsv}"
mkdir -p "$(dirname "$log")"
text=$(cat)
printf '%s\t%s\n' "$(date -Iseconds)" "$(printf '%s' "$text" | tr '\t\n' '  ')" >> "$log"
printf '%s' "$text"
```

Then:

```bash
chmod +x ~/.local/bin/voxtype-history
voxtype config get output.post_process.command      # check for an existing command first
voxtype config set output.post_process.command "$HOME/.local/bin/voxtype-history"
systemctl --user restart voxtype
```

If a post-process command already exists, keep it and chain the logger after
it, for example `sed 's/uh, //g' | ~/.local/bin/voxtype-history`, so the log
records the text as typed.

Each line of `~/.local/share/voxtype/history.tsv` is a timestamp, a tab and
one dictation. The file is readable only by the user.

To turn it off, remove the command, or put back the user's previous command:

```bash
voxtype config unset output.post_process.command
systemctl --user restart voxtype
```

Turning it off keeps the existing log. Delete `history.tsv` only if the user asks.
