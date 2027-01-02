//! Default configuration template.

/// Default configuration file content
pub const DEFAULT_CONFIG: &str = r#"# Voxtype Configuration
#
# Location: ~/.config/voxtype/config.toml
# All settings can be overridden via CLI flags

# Local speech recognition engine for new installs.
# Parakeet Ultra (Q4_K_M, 486 MB) runs fast on CPU and Vulkan GPU across 25
# European languages with automatic language detection. Set engine = "whisper"
# (or run `voxtype setup model`) at any time to switch to Whisper or another engine.
engine = "parakeet"

# State file for external integrations (Waybar, polybar, etc.)
# Use "auto" for default location ($XDG_RUNTIME_DIR/voxtype/state),
# a custom path, or "disabled" to turn off. The daemon writes state
# ("idle", "recording", "transcribing") to this file whenever it changes.
# Required for `voxtype record toggle` and `voxtype status` commands.
state_file = "auto"

[hotkey]
# Key to hold for push-to-talk
# Common choices: SCROLLLOCK, PAUSE, RIGHTALT, F13-F24
# On macOS: F13-F20 supported (PrintScreen/ScrollLock/Pause arrive as F13/F14/F15)
# Use `evtest` to find key names for your keyboard
key = "SCROLLLOCK"

# Additional keys that trigger the same action (e.g., one per keyboard)
# You can also set `key = ["INSERT", "RIGHTALT"]` directly
# additional_keys = ["RIGHTALT"]

# Optional modifier keys that must also be held
# Example: modifiers = ["LEFTCTRL", "LEFTALT"]
modifiers = []

# Activation mode: "push_to_talk" or "toggle"
# - push_to_talk: Hold hotkey to record, release to transcribe (default)
# - toggle: Press hotkey once to start recording, press again to stop
# mode = "push_to_talk"

# Enable built-in hotkey detection (default: true)
# Set to false when using compositor keybindings (Hyprland, Sway) instead
# When disabled, use `voxtype record start/stop/toggle` to control recording
# enabled = true

# Modifier key to select secondary model (evdev input mode only)
# When held while pressing the hotkey, uses whisper.secondary_model instead
# Example: model_modifier = "LEFTSHIFT"  # Shift+hotkey uses secondary model
# model_modifier = "LEFTSHIFT"

[audio]
# Audio input device ("default" uses system default)
# List devices with: voxtype info devices
# (or `arecord -L`). This takes an ALSA device name, not a PulseAudio
# or PipeWire source name -- names from `pactl list sources` will not work.
device = "default"

# Sample rate in Hz (whisper expects 16000)
sample_rate = 16000

# Maximum recording duration in seconds (safety limit)
max_duration_secs = 60

# Keep the audio of a recording whose transcription failed, so it can be
# retried with `voxtype transcribe <file>`. The 20 most recent are kept in
# ~/.local/state/voxtype/failed-audio/, readable only by you. Set to false to
# write nothing; a dictation whose transcription fails is then lost.
# keep_failed_recordings = true

# Wait for the input device to deliver real audio before playing the
# recording-start cue and showing the OSD (up to 1.5s). Input devices
# resuming from idle suspend produce ~0.5s of silence; speaking into that
# window loses the first word. Disable if your source emits exact digital
# silence when quiet (e.g. some noise suppressors) and the cue feels late.
# wait_for_device = true

# Keep the microphone capture stream open for up to this many seconds after
# a dictation stops (or cancels cleanly) so back-to-back dictations start with
# zero PipeWire wake-up delay (0..=120, 0 = off). Note: the desktop microphone
# privacy indicator remains active during this window.
# warm_mic_secs = 0

# Milliseconds of in-memory rolling pre-roll audio prepended when a take starts
# on a warm microphone stream (0..=2000). Unused on cold starts or when
# warm_mic_secs = 0. Excluded from the too-short guard and saved failed audio.
# pre_roll_ms = 250

# Keep recording after the hotkey is released until the microphone goes quiet,
# for at most this many milliseconds, so a word still being spoken isn't cut
# off. Stops at once when it's already quiet. 0 disables it.
# stop_tail_ms = 0

# Pause MPRIS media players (Spotify, Firefox, etc.) before recording starts,
# then resume them as soon as recording stops. Talks D-Bus directly; no external
# playerctl binary required.
# pause_media = false

# MPRIS player bus-name suffixes to skip when pausing. Matched against the
# part after `org.mpris.MediaPlayer2.` either exactly or as a `<entry>.*`
# prefix (e.g. "chromium" matches "chromium.instance1872063"). Useful for
# ignoring browsers whose MPRIS status is unreliable.
# pause_media_ignored_players = ["chromium", "firefox"]

# Lower active media stream volume while recording, then restore it as soon as
# recording stops. This is separate from pause_media; enable one behavior or
# the other depending on whether you want media paused or only quieter.
# duck_media = false
#
# Percent of its current amplitude a ducked stream keeps: 70 keeps media at
# 70% (-3.1 dB), 50 at half (-6 dB). Converted internally to PulseAudio's
# cubic scale, so what you configure is what you hear.
# duck_media_volume_percent = 34
#
# Fade the ducking ramp instead of jumping straight to the target volume. The
# same duration is used going down and coming back up; 0 keeps the previous
# instant behavior.
# duck_media_fade_ms = 150

# Auto-stop an external-trigger recording (`voxtype record start`, e.g. from
# a wake-word integration) after this many seconds of silence. Unset by
# default: the recording only ends on an explicit `record stop`/`record
# toggle`. Never applies to hotkey-driven push-to-talk/toggle recordings,
# which already have an explicit user-driven stop.
# external_trigger_silence_timeout_secs = 2.0

# Peak level (dBFS) at or above which a frame counts as speech for
# external_trigger_silence_timeout_secs above. -20 sits above typical
# laptop-mic noise (~-30 dBFS); raise it (toward 0) on a noisier mic,
# lower it if soft speech isn't resetting the silence timer. A frame only
# counts once a short burst sustains it, so stray noise spikes don't count.
# external_trigger_speech_threshold_dbfs = -20.0

# [audio.dead_input]
# Stop a recording when the selected input delivers only exact digital
# silence (every sample zero). Any sample that is not zero, however quiet,
# counts as input, so a noise-gated microphone is only stopped if you say
# nothing for the whole window. The daemon then plays the error cue and names
# the source in a desktop notification.
# enabled = true
#
# How long the input may stay at exact zero, after a 100 ms settling period.
# window_ms = 5000
#
# A 100 ms frame at this level (after a 150 Hz high-pass filter) ends the
# check early as live. It cannot stop a recording.
# threshold_dbfs = -100.0

# [audio.feedback]
# Enable audio feedback sounds (beeps when recording starts/stops)
# enabled = true
#
# Sound theme: "default", "subtle", "mechanical", or path to custom theme directory
# theme = "default"
#
# Volume level (0.0 to 1.0)
# volume = 0.7

[parakeet]
# Default model for new installs (native GGUF via voxasr)
# Options: parakeet-ultra-Q4_K_M.gguf (486 MB, default), parakeet-ultra-Q8_0.gguf (740 MB),
#          parakeet-ultra-F16.gguf (1.26 GB), parakeet-tdt-0.6b-v3-Q8_0.gguf
model = "parakeet-ultra-Q4_K_M.gguf"
# Live streaming: false (batch), true (auto), "native", or "window" (uses [streaming])
# streaming = false

# [tinyasr]
# Telegram TinyASR (~35-48 MB INT4 Zipformer, 75+ languages, pure Rust CPU)
# Only used when engine = "tinyasr". Download packs with: voxtype setup --download --model en-ru-uk.tzf
# model = "en-ru-uk.tzf"
# language = "auto"             # "auto" (uses tinylid.bin), "en", "sr-Latn", or ["en", "ru"]
# initial_prompt = ""           # Optional context biasing terms
# beam_size = 4                 # Beam width (>= 1; 1 = greedy)
# streaming = false             # Native live streaming
# on_demand_loading = false

[whisper]
# Transcription backend: "local" or "remote"
# - local: Use whisper.cpp locally (default)
# - remote: Send audio to a remote whisper.cpp server or OpenAI-compatible API
# backend = "local"

# Model to use for transcription (local backend)
# Options: tiny, tiny.en, base, base.en, small, small.en, medium, medium.en, large-v3, large-v3-turbo
# .en models are English-only but faster and more accurate for English
# large-v3-turbo is faster than large-v3 with minimal accuracy loss (recommended for GPU)
# Or provide absolute path to a custom .bin model file
model = "base.en"

# Language for transcription
# Options:
#   - Single language: "en", "fr", "de", etc.
#   - Auto-detect all: "auto"
#   - Constrained auto-detect: ["en", "fr"] (detects from allowed set only)
# The array form helps with multilingual users where Whisper might misdetect
# the language, especially for short sentences.
# See: https://github.com/openai/whisper#available-models-and-languages
language = "en"

# Per-language score multipliers for constrained language detection
# (when `language` is an array such as ["en", "pl"]).
# Values below 1.0 make a language harder to pick; values above 1.0 make it
# easier; missing languages default to 1.0. Applied after close-relative pooling.
# language_weights = { en = 1.0, pl = 0.5 }

# Translate non-English speech to English
translate = false

# Number of CPU threads for inference (omit for auto-detection)
# threads = 4

# GPU device index for Vulkan/CUDA backend selection.
# On multi-GPU systems, whisper.cpp may default to the integrated GPU (index 0),
# causing slower transcription. For different-vendor setups (e.g., Intel iGPU +
# NVIDIA dGPU), use VOXTYPE_VULKAN_DEVICE=nvidia instead (simpler).
# Use gpu_device for same-vendor GPUs or precise index control.
# gpu_device = 1

# Fail instead of falling back to the CPU when a GPU build finds no GPU
# (default: false). Without it, whisper.cpp loads the model on the CPU and a
# dictation can take minutes. A CPU-only build always fails this check.
# gpu_required = false

# Enable flash attention for GPU inference (default: false)
# Reduces memory usage (~75%) and improves speed (~10%) on CUDA/Vulkan.
# flash_attention = false

# Initial prompt to provide context for transcription
# Use this to hint at terminology, proper nouns, or formatting conventions.
# Example: "Technical discussion about Rust, TypeScript, and Kubernetes."
# initial_prompt = ""

# --- Multi-model settings ---
#
# Secondary model for difficult audio (used with hotkey.model_modifier or CLI --model)
# secondary_model = "large-v3-turbo"
#
# List of available models that can be requested via CLI --model flag
# available_models = ["large-v3-turbo", "medium.en"]
#
# Maximum models to keep loaded in memory (LRU eviction when exceeded)
# Default: 2 (primary + one secondary). Only applies when gpu_isolation = false.
# max_loaded_models = 2
#
# Seconds before unloading idle secondary models (0 = never auto-unload)
# Default: 300 (5 minutes). Only applies when gpu_isolation = false.
# cold_model_timeout_secs = 300
#
# Per-model overrides for language, initial_prompt, and translate.
# Keys match the configured model string, filename/basename, or canonical ggml filename.
# Unset fields inherit from [whisper]; CLI --language / record start --language still win.
# [whisper.overrides."ggml-breeze-asr-25-q8_0.bin"]
# language = "zh"
# initial_prompt = "以下是繁體中文的句子。"
# translate = false

# --- Eager processing settings (deprecated; use [eager] below) ---
#
# Legacy [whisper] fallback keys for [eager] enabled / chunk_secs:
# eager_processing = false
# eager_chunk_secs = 5.0

# --- Remote backend settings (used when backend = "remote") ---
#
# Hosted provider preset: "groq", "openai", "together", "mistral" or
# "aiapi_network".
# Fills in the endpoint and model. The API key is read from
# ~/.config/voxtype/keys/<provider> or the provider's variable (GROQ_API_KEY
# etc.), never from this file unless remote_api_key is set below.
# Run `voxtype setup remote --list` for details.
# remote_provider = "groq"
#
# Remote server endpoint URL (required for remote backend without a preset)
# Examples:
#   - whisper.cpp server: "http://192.168.1.100:8080"
#   - OpenAI API: "https://api.openai.com"
# remote_endpoint = "http://192.168.1.100:8080"
#
# Request path appended to remote_endpoint
# Defaults to "/v1/audio/transcriptions" ("/v1/audio/translations" when
# translate = true). A stock whisper.cpp server only serves "/inference";
# when this is set the same path is used for transcription and translation.
# remote_path = "/inference"
#
# Model name to send to remote server (default: "whisper-1")
# remote_model = "whisper-1"
#
# Keyword hints sent as repeated keywords[] fields for OpenAI gpt-transcribe
# models (ignored for other models and endpoints)
# remote_keywords = ["Voxtype", "PipeWire"]
#
# API key for remote server (optional, or use VOXTYPE_WHISPER_API_KEY env var)
# remote_api_key = ""
#
# File holding only the API key, to keep it out of this file
# remote_api_key_file = "~/.config/voxtype/keys/my-server"
# Audio format uploaded to the remote endpoint: "wav" (default) or "opus"
# Ogg Opus compresses 16 kHz mono speech about 8-10x for slow links, but only
# enable it for servers that decode Ogg Opus.
# remote_audio_format = "wav"
#
# Ogg Opus bitrate in kbps when remote_audio_format = "opus" (default: 32)
# remote_opus_bitrate_kbps = 32
#
# Timeout for remote requests in seconds (default: 30)
# remote_timeout_secs = 30
#
# Send an explicit "language=auto" field when language = "auto" (default: false)
# By default the language field is omitted in auto mode, which OpenAI-compatible
# endpoints treat as auto-detect. whisper.cpp's server instead falls back to its
# own -l setting (default "en"); enable this so "auto" is sent explicitly.
# remote_send_auto_language = true
#
# When the remote server can't be reached (no connection, timeout, 5xx, 408
# or 429), transcribe with the local model set by `model` above instead of
# failing. A rejected key or other 4xx error still fails. (default: false)
# remote_fallback = true

# --- Streaming recovery ---
#
# Applies to every streaming backend. If a backend errors, never finishes after
# stop, or finishes with no text although the audio holds speech, Voxtype
# transcribes the capture with the configured batch backend.
# [streaming_recovery]
# enabled = true
# stop_timeout_secs = 30

# --- Eager processing (shared across all batch engines) ---
#
# Splits audio at quiet boundaries and transcribes chunks while recording
# continues, reducing perceived latency on slower machines for Whisper,
# Cohere, Parakeet, GGUF, and other batch engines.
# [eager]
# enabled = false
# chunk_secs = 5.0

# --- Shared inference and idle model unloading ---
#
# Unload resident local models after N seconds of inactivity (0 = never).
# Keeps models warm across back-to-back dictations and preserves streaming
# mode; lazily reloads on the next recording. Also accepted at top level as
# `unload_after_idle_secs = 900`.
# [inference]
# unload_after_idle_secs = 0

# --- Deepgram cloud transcription ---
# Select with the root setting: engine = "deepgram"
# The API key never goes in this file: set DEEPGRAM_API_KEY, or put the key
# alone in ~/.config/voxtype/keys/deepgram (chmod 600).
# Dictation streams 16 kHz mono audio to Deepgram's realtime API while you
# speak; with streaming = false, the finished recording is sent as a WAV.
# [deepgram]
# api_key_file = "~/.config/voxtype/keys/deepgram"   # the default
# model = "nova-3"
# language = "en"       # BCP-47 code, "auto" (finished recordings only), or "multi"
# smart_format = true
# mip_opt_out = true
# streaming = true
# endpointing_ms = 300  # streaming: silence that ends a segment; unset uses Deepgram's default
# timeout_secs = 30
# endpoint = "https://api.deepgram.com/v1/listen"
# --- xAI Grok cloud transcription ---
# Select with the root setting: engine = "xai"
# The API key never goes in this file: set XAI_API_KEY, or put the key
# alone in ~/.config/voxtype/keys/xai (chmod 600).
# The finished recording is sent to xAI when you stop recording.
# [xai]
# api_key_file = "~/.config/voxtype/keys/xai"   # the default
# language = "en"       # ISO 639-1 code; unset or "auto" detects the language
# format = true         # numbers and dates as written; needs a language
# timeout_secs = 120
# --- AssemblyAI Dictation (cloud) ---
# Select with the root setting: engine = "assemblyai"
# The API key never goes in this file: set ASSEMBLYAI_API_KEY, or put the
# key alone in ~/.config/voxtype/keys/assemblyai (chmod 600).
# The finished recording is sent to AssemblyAI when you stop recording.
# [assemblyai]
# api_key_file = "~/.config/voxtype/keys/assemblyai"   # the default
# cleanup = true          # filler words and self-corrections removed
# language_codes = []     # e.g. ["en"] or ["en", "es"]; empty lets AssemblyAI decide
# stt_prompt = "A standup about the Hyprland port"     # context, up to 6000 characters
# llm_instruction = "Rewrite as a bulleted list"       # replaces the default cleanup
# rewrite_mode = "smart"  # or "fast"
# timeout_secs = 90

# --- ElevenLabs Scribe (cloud) ---
# Select with the root setting: engine = "elevenlabs"
# The API key never goes in this file: set ELEVENLABS_API_KEY, or put the
# key alone in ~/.config/voxtype/keys/elevenlabs (chmod 600).
# Audio is streamed to ElevenLabs while you speak (realtime, partials), or
# the finished recording is sent when you stop (batch).
# [elevenlabs]
# api_key_file = "~/.config/voxtype/keys/elevenlabs"   # the default
# mode = "realtime"        # "partials" also types provisional text; "batch" waits for stop
# region = "global"        # or "us", "eu", "india", "singapore"
# language_code = "en"     # unset lets ElevenLabs detect it
# model = "scribe_v3"                # batch model
# realtime_model = "scribe_v3_live"  # realtime and partials model
# commit_strategy = "vad"  # or "manual": commit once, when you stop
# no_verbatim = false      # true drops filler words and false starts
# vad_silence_threshold_secs = 1.5

[output]
# Primary output mode: "type" or "clipboard"
# - type: Simulates keyboard input at cursor position (requires ydotool)
# - clipboard: Copies text to clipboard (requires wl-copy)
mode = "type"

# Fall back to clipboard if typing fails
fallback_to_clipboard = true

# Keep the text of a transcription no output method could deliver, so it can
# be recovered. The 200 most recent are kept in
# ~/.local/state/voxtype/undelivered/, readable only by you, and the failure
# notification names the file. Set to false to save no file and keep the text
# out of the notification; an undelivered dictation is then lost.
# keep_undelivered_text = true

# Streaming engines only: when streamed text is output. "live" types each
# segment as you speak (no post-processing). "on_stop" transcribes while you
# speak but types nothing until you stop, then processes the whole transcript
# once, like a batch dictation (text cleanup, the post-process command, the
# output mode).
# streaming_commit = "live"

# Streaming engines: a file that shows the words heard so far, for an OSD or
# status bar ("auto" = $XDG_RUNTIME_DIR/voxtype/live_text). Emptied when the
# dictation is over.
# streaming_preview_file = "auto"
# With streaming_commit = "on_stop": on stop, transcribe the whole recording
# again with the engine's batch mode and output that instead of the streamed
# text (kept if the pass fails). More accurate, and slower to arrive.
# streaming_final_pass = false

# Custom driver order for type mode (optional)
# Default order: wtype -> dotool -> ydotool -> clipboard
# Customize to prefer a specific driver or change the fallback order.
# Available drivers: wtype, eitype, portal, dotool, xdotool, kwtype, kwin-type, ydotool, clipboard, xclip, fcitx5, wl-ime-type
# fcitx5 (opt-in) commits text through the fcitx5 input method and the
# separate fcitx5-dictation add-on, without key presses; with no text field
# focused, the next driver (clipboard) takes the text:
#   driver_order = ["fcitx5", "clipboard"]
# wl-ime-type (opt-in) commits text on Wayland via zwp_input_method_v2 without
# a running IME daemon or clipboard; with no text-input-v3 field focused, it
# times out (wl_ime_type_timeout_ms) and falls through to the next driver:
#   driver_order = ["wl-ime-type", "clipboard"]
# Example: prefer ydotool over dotool:
#   driver_order = ["wtype", "ydotool", "dotool", "clipboard"]
# Example: use only ydotool, no fallback:
#   driver_order = ["ydotool"]
# Paste mode on Hyprland can send its paste keystroke through Hyprland
# itself ("hyprland", paste mode only, skipped elsewhere), which fixes
# Shift+Insert arriving as Shift+Escape in XWayland apps:
#   driver_order = ["hyprland", "wtype", "eitype", "ydotool"]
# driver_order = ["wtype", "dotool", "ydotool", "clipboard"]

# Per-language XKB layout variants for multilingual dictation.
# Use this with language arrays such as `language = ["en", "ru"]` when a
# language needs a variant that should not apply to other languages.
# Built-in layout defaults already include `ru = "ru"` in language_to_layout.
# [output.language_to_variant]
# ru = "phonetic"

# Delay between typed characters in milliseconds
# 0 = fastest possible, increase if characters are dropped
type_delay_ms = 0

# Automatically submit (send Enter key) after outputting transcribed text
# Useful for chat applications, command lines, or forms where you want
# to auto-submit after dictation
# auto_submit = true

# Per-application auto-submit overrides. Maps a window pattern to whether
# auto_submit applies in that app. Patterns are case-insensitive substrings
# matched against the focused window's class (e.g. "Slack", "kitty") or
# title; the longest matching pattern wins. When no pattern matches, the
# global auto_submit setting above applies. An empty pattern ("") matches
# every window and can act as a catch-all.
# The focused window is queried from the compositor (hyprctl, swaymsg, or
# niri msg; on macOS the frontmost app name). On unsupported compositors
# the global setting applies.
#
# [output.auto_submit_apps]
# Slack = true    # chat: submit after every dictation
# discord = true
# obsidian = false
# kitty = false   # terminal running neovim: never submit

# Convert newlines to Shift+Enter instead of regular Enter
# Useful for applications where Enter submits (e.g., Cursor IDE, Slack, Discord)
# shift_enter_newlines = false

# Prefix wtype output with a Shift key press/release
# Workaround for apps (e.g., Discord) that drop the first CJK character
# wtype_shift_prefix = false

# Keystroke for paste mode (default: "auto")
# "auto" sends ctrl+v to GUI apps and paste_keys_terminal to terminals,
# detected on Hyprland, Sway and niri. Terminals pass ctrl+v to the program
# inside them (Codex CLI reads it as "paste an image"), so they need their
# own keystroke. An explicit value such as "shift+insert" is sent everywhere.
# paste_keys = "auto"
# paste_keys_terminal = "ctrl+shift+v"

# Restore clipboard content after paste mode (default: false)
# Saves clipboard before transcription, restores it after paste keystroke
# Only applies to mode = "paste". Useful when you want to preserve your
# existing clipboard content across dictation operations.
# restore_clipboard = false

# Delay after paste before restoring clipboard (milliseconds)
# Allows time for the paste operation to complete (default: 200)
# restore_clipboard_delay_ms = 200

# Hyprland paste guard (default: false): only send the Hyprland paste shortcut
# if the window active when recording started is still focused and physical
# modifiers are released. Otherwise keep the transcript on the clipboard with a
# copied outcome, without changing focus or falling back to other keystroke tools.
# hyprland_require_original_window = false

# Wait for modifier keys to be released before typing (default: true)
# Prevents transcribed letters from combining with held modifiers (Ctrl/Alt/
# Shift/Super) and triggering compositor or application keybindings. Needs to
# read /dev/input (the 'input' group); without it the guard is skipped and
# output proceeds as before. Compositor submaps (voxtype setup compositor)
# avoid the problem without that access.
# wait_for_modifier_release = true

# Maximum milliseconds to wait for modifier release before falling back to
# clipboard output. Prevents a stuck modifier from indefinitely blocking
# transcription delivery. (default: 750)
# modifier_release_timeout_ms = 750

# Maximum milliseconds to wait for wl-ime-type to commit each chunk before
# treating focus as missing and falling back to the next driver (default: 2000)
# wl_ime_type_timeout_ms = 2000

# Pre/post output hooks (optional)
# Commands to run before and after typing output. Useful for compositor integration.
# Example: Block modifier keys during typing with Hyprland submap:
#   pre_recording_command = "hyprctl dispatch submap voxtype_recording"
#   pre_output_command = "hyprctl dispatch submap voxtype_suppress"
#   post_output_command = "hyprctl dispatch submap reset"
# See troubleshooting docs for the required Hyprland submap configuration.
# Note: usually unnecessary now that wait_for_modifier_release is enabled by
# default; the submap workaround is only needed if /dev/input is unreadable.

# Global switch for post-processing (default: true).
# Set to false to disable [output.post_process], profile post_process_command,
# and meeting post-processing without removing their configuration.
# post_process_enabled = true

# Post-processing command (optional)
# Pipe transcribed text through an external command for cleanup before output.
# The command receives text on stdin and outputs processed text on stdout.
# Useful for LLM-based text cleanup, grammar correction, filler word removal.
# On any failure (timeout, error), falls back to original transcription.
#
# [output.post_process]
# command = "ollama run llama3.2:1b 'Clean up this dictation. Fix grammar, remove filler words. Output only the cleaned text:'"
# timeout_ms = 30000  # 30 second timeout (generous for LLM)
# trim = true         # Strip leading/trailing whitespace from output (default: true)
# fallback_on_empty = true  # Use original text if command returns empty (default: true)
# edit_list = false         # Require a JSON edit list and apply only exact matches
#
# Or let a chat model do the cleanup instead of a command. WARNING: this adds
# roughly 2 to 6 seconds to every dictation, and on a timeout or any failure
# the original text is typed.
# backend = "omarchy"   # the text model Omarchy runs locally (`omarchy models`);
#                       # voxtype never starts one
# backend = "openai"    # any OpenAI-compatible server:
# url = "http://127.0.0.1:8080/v1"
# model = "qwen3"
# api_key_file = "~/.config/llama/key"
# prompt = "..."        # replaces the built-in cleanup instructions
# reasoning_effort = "low"  # sent as reasoning_effort; reasoning models think
#                           # first by default, which adds latency

[output.notification]
# Show notification when recording starts (hotkey pressed)
on_recording_start = false

# Show notification when recording stops (transcription beginning)
on_recording_stop = false

# Show notification with transcribed text after transcription completes
on_transcription = true

# Show notification when no speech is detected and the recording is discarded.
# This is especially useful because VAD is enabled for new installations below.
on_no_speech = true

# When text cleanup or post_process changed the transcription, show the edits
# as a word diff in the notification instead of a plain preview.
show_edits = true

# Notification urgency level: "low", "normal", or "critical".
# On GNOME, "low" notifications are delivered to the drawer without a popup banner.
# Use "normal" (default) to ensure notifications appear as banners.
# urgency = "normal"

[text]
# Optional English-only trained cleanup. Download its model first with:
#   voxtype setup lard
# The model is licensed CC BY-SA 4.0, separately from Voxtype's MIT code:
#   https://models.voxtype.io/text/lard-disfluency-v1.MODEL_CARD.md
# Turning this on does not download anything. Without the model the stage is
# skipped and voxtype doctor says so.
# lard_disfluency = false
# lard_model_path = "/path/to/lard-disfluency-v1.vxdf"
#
# The language you dictate in, for cleanup that depends on it (the stage above
# is English-only). Leave it on "auto" unless your model handles several
# languages and detects them automatically: an engine language that is set,
# or an English-only model, already answers the question and wins over this.
# It is not sent to the transcription engine.
# language = "auto"
#
# Text processing options (word replacements, spoken punctuation)
#
# Restore punctuation, sentence boundaries, and casing for plain CTC engines
# (Paraformer, Dolphin, Omnilingual, Parakeet CTC, and SenseVoice when its own
# ITN is disabled). Off by default so an upgrade never changes existing
# dictation. Download the local model first:
#   voxtype setup punctuation
# punctuation_casing = false
#
# Enable spoken punctuation conversion (e.g., say "period" to get ".")
spoken_punctuation = false
#
# Custom word replacements (case-insensitive)
# replacements = { "vox type" = "voxtype" }
# Or grow this table from a real correction: voxtype learn --from-selection
#
# Smart auto-submit: say "submit" at the end of dictation to press Enter.
# The word "submit" is stripped from the output text and Enter is pressed.
# smart_auto_submit = false
#
# Remove filler words like "uh" and "um" from transcribed text. Held
# pronunciations ("uhhhh", "ummm", "hmmm") are matched too.
# Enabled for new installations. Set filter_filler_words = false to disable, or override
# the word list via filler_words.
filter_filler_words = true
# filler_words = ["uh", "um", "er", "ah", "eh", "hmm", "hm", "mm", "mhm"]
#
# Remove the punctuation the speech model adds, so the only punctuation is
# what you say. Pair with spoken_punctuation = true.
# strip_model_punctuation = false
#
# Collapse restart disfluencies: a phrase you interrupt and restart by
# repeating a word ("the independent tool. the independent booking tool"),
# back-to-back stutters ("the the the"), and explicit retractions
# ("scratch that", "I'm sorry"). Off by default, because a wrong guess
# deletes words you actually said.
collapse_restarts = false
#
# Convert dictated quantities to written form: "twenty five dollars" becomes
# "$25", "three thirty p m" becomes "3:30 p.m.". Only sentences that look like
# they are about a quantity are touched, and a lone number word is never made
# a digit, so "one of the things" and "no one knows" are left alone.
# Enabled for new installations. Requires a build with the `itn` feature.
format_numbers = true
#
# Repair sentence boundaries the engine placed at a pause: join a fragment
# split off mid-sentence ("what are the other phases? we have here.") and
# give a structurally interrogative sentence its question mark.
repair_sentence_breaks = true

[osd]
# On-screen display frontend.
# - auto: Quickshell when qs and a Wayland session are available, else gtk4,
#   else native (default)
# - gtk4: GTK4 + layer-shell frontend
# - native: lightweight software-rendered frontend with the Quickshell look
# - quickshell: QML frontend with recipe/style customization
frontend = "auto"

# Quickshell style customization. These fields are ignored by gtk4; native
# draws the default card with the style's colours, frame and first layers.
# style can be "default", an installed package name, or a package path.
style = "default"

# Palette source for Quickshell recipes. Leave unset to let a selected
# package manifest choose its palette, falling back to Omarchy.
# - omarchy: inherit colors from ~/.config/omarchy/current/theme/colors.toml
# - fallback: use Voxtype's built-in palette
# - package: use package colors when a style package provides them
# - custom: use literal recipe colors
# palette = "omarchy"

# Quickshell host layout: compact, wide, minimal, pill, tile, orb, or custom.
layout = "compact"

# Quickshell host frame. Background/border accept semantic color roles,
# literal CSS colors, or "none". border = "aura" draws an animated
# gradient edge that brightens with your voice.
# [osd.frame]
# background = "background"
# border = "state"
# glow = true
# halo = true

# Explicit trusted QML/style package path. Custom QML is trusted code.
# plugin_path = "/path/to/voxtype-osd-package"

# Declarative Quickshell visual recipe. Layers render in order.
# [[osd.visual.layers]]
# type = "bars"       # shadow, waveform, line, bars, dots, pulse, ring, meter, background, icon, label
# source = "peak"     # peak, rms, vad, state
# color = "accent"    # Omarchy token or literal color
# order = 10
# gain = 1.0
# opacity = 1.0
# mirror = true

[vad]
# Voice Activity Detection - filters silence-only recordings
# Prevents Whisper hallucinations on silent audio
# The energy backend needs no extra model download and works with every engine.
enabled = true
backend = "energy"
threshold = 0.5      # 0.0 = sensitive, 1.0 = aggressive
min_speech_duration_ms = 100  # Minimum speech required
# Score Silero VAD incrementally during batch recording to reduce stop latency
# (applies only to the whisper/Silero backend; default: false).
# streaming_check = false

[meeting]
# Meeting mode: record and transcribe calls and long sessions with
# `voxtype meeting start`, the tray, or Voxtype Meetings.
enabled = true

[history]
# Dictation history: every dictation, including failed and cancelled ones,
# as one plain JSON line in ~/.local/share/voxtype/history/YYYY-MM-DD.jsonl.
# Browse it with `voxtype history`, search it with `voxtype history search`,
# and pause it with `voxtype history pause` before dictating something private.
enabled = true
# Days to keep; older days are deleted. 0 keeps history forever.
# retention_days = 30
# Apps whose dictations are never recorded, matched against the focused
# window's class (Hyprland, Sway and niri can report it).
# exclude_apps = ["KeePassXC", "Bitwarden", "1Password", "Proton Pass"]
# record_app = true
# Window titles can hold email subjects, document names and URLs.
# record_window_title = false

# Local speech-to-text API: an OpenAI-compatible POST /v1/audio/transcriptions
# served by the daemon with the model it already has loaded, for tools that
# take an OpenAI base URL (http://127.0.0.1:8573/v1). Off by default.
# Restart the daemon after changing.
# [api]
# enabled = false
# Any address other than loopback exposes the API to the network; set a key
# (api_key_file below) if you do that.
# host = "127.0.0.1"
# port = 8573
# max_upload_mb = 25
# max_audio_secs = 600
# Requests allowed to wait while another API request transcribes; the rest
# get HTTP 429.
# max_queued_requests = 4
# Require `Authorization: Bearer <key>` on every request except /healthz.
# The key is read from VOXTYPE_LOCAL_API_KEY, this file, the systemd
# credential voxtype-local-api-key, or ~/.config/voxtype/keys/local-api;
# with none of them the API needs no key. Never put the key itself here.
# api_key_file = "~/.config/voxtype/keys/local-api"

# Native Linux system tray is enabled by default. Set false to opt out.
# [tray]
# enabled = true

# On Omarchy, the daemon links the packaged Voxtype panel into
# ~/.config/omarchy/plugins on first start. Set false to opt out; run
# `voxtype setup omarchy` to link it by hand.
# [omarchy]
# link_settings_plugin = true

# [status]
# Status display icons for Waybar/tray integrations
#
# Icon theme (or path to custom theme file):
#   Font-based (require specific fonts):
#     - "emoji"     - Default emoji icons (🎙️ 🎤 ⏳)
#     - "nerd-font" - Nerd Font icons (requires Nerd Font)
#     - "material"  - Material Design Icons (requires MDI font)
#     - "phosphor"  - Phosphor Icons (requires Phosphor font)
#     - "codicons"  - VS Code icons (requires Codicons font)
#     - "omarchy"   - Omarchy distro icons
#   Universal (no special fonts needed):
#     - "minimal"   - Simple Unicode (○ ● ◐ ×)
#     - "dots"      - Geometric shapes (◯ ⬤ ◔ ◌)
#     - "arrows"    - Media player style (▶ ● ↻ ■)
#     - "text"      - Plain text ([MIC] [REC] [...] [OFF])
# icon_theme = "emoji"
#
# Per-state icon overrides (optional, takes precedence over theme)
# [status.icons]
# idle = "🎙️"
# recording = "🎤"
# transcribing = "⏳"
# stopped = ""

# [vocabulary]
# Names and jargon for every recording, with or without a profile: they bias
# the engine and correct the final text. A profile's own vocabulary is added
# after these terms.
# terms = ["Voxtype", "Hyprland", "PipeWire"]
# terms_file = "~/.config/voxtype/vocabulary.json"

# [profiles]
# Named profiles for context-specific vocabulary and post-processing
# Use with: voxtype record start --profile slack
#
# [profiles.slack]
# post_process_command = "ollama run llama3.2:1b 'Format for Slack...'"
#
# [profiles.code]
# post_process_command = "ollama run llama3.2:1b 'Format as code comment...'"
# output_mode = "clipboard"
#
# [profiles.code.vocabulary]
# terms = ["Tokio", "serde", "rustfmt"]
# terms_file = "/path/to/team-terms.json"
"#;

/// Curated Omarchy desktop mishearing replacements seeded on fresh Omarchy
/// installs (#1132). Aggressive short stems (e.g. "marchi", "marchy") and real
/// names ("omari", "omachi") are intentionally omitted to avoid false positives.
const OMARCHY_REPLACEMENTS: &str = r#"
[text.replacements]
# Omarchy was found when this file was written, so common mishearings of
# Omarchy and its desktop terms are prefilled here. Edit or remove any entry
# here or in Settings.
"oh marky" = "Omarchy"
"oh marchy" = "Omarchy"
"omar g" = "Omarchy"
"omar key" = "Omarchy"
"oma key" = "Omarchy"
"o'marchy" = "Omarchy"
"a marchy" = "Omarchy"
"omarchi" = "Omarchy"
"omarchie" = "Omarchy"
"omarchey" = "Omarchy"
"omarci" = "Omarchy"
"omarji" = "Omarchy"
"omargie" = "Omarchy"
"amarji" = "Omarchy"
"amarchi" = "Omarchy"
"amarkey" = "Omarchy"
"amarchy" = "Omarchy"
"ohmachi" = "Omarchy"
"omaki" = "Omarchy"
"omarchibot" = "Omarchy Bot"
"omarchybot" = "Omarchy Bot"
"hyperland" = "Hyprland"
"hyper land" = "Hyprland"
"quick shell" = "Quickshell"
"vox type" = "Voxtype"
"voxtape" = "Voxtype"
"vox tape" = "Voxtype"
"moxta" = "Voxtype"
"#;

/// What the generated config adds on an Omarchy install, after `[meeting]`:
/// summaries and Ask use Omarchy's local text model when one is running.
const OMARCHY_SUMMARY: &str = r#"
[meeting.summary]
# Omarchy was found when this file was written, so meeting summaries and
# `voxtype meeting ask` use the text model Omarchy runs on this machine
# (`omarchy models`), with no agent consent needed since nothing leaves the
# machine. Voxtype never starts a model. With none running, they fall back to
# your coding agent or Ollama as before. Pin a model with omarchy_model.
backend = "omarchy"
"#;

fn insert_after(content: String, anchor: &str, addition: &str) -> String {
    match content.find(anchor) {
        Some(at) => {
            let end = at + anchor.len();
            format!("{}{}{}", &content[..end], addition, &content[end..])
        }
        None => content,
    }
}

/// The config a new installation gets. On an Omarchy install it also
/// prefills curated Omarchy mishearing replacements and chooses Omarchy's
/// local text model for meeting summaries. Existing configs are never
/// rewritten, so they keep whatever they chose.
pub fn generated_config_content(omarchy: bool) -> String {
    let content = default_config_content();
    if !omarchy {
        return content;
    }
    const TEXT_ANCHOR: &str = "repair_sentence_breaks = true\n";
    const MEETING_ANCHOR: &str =
        "voxtype meeting start`, the tray, or Voxtype Meetings.\nenabled = true\n";
    let content = insert_after(content, TEXT_ANCHOR, OMARCHY_REPLACEMENTS);
    insert_after(content, MEETING_ANCHOR, OMARCHY_SUMMARY)
}

/// The config written by `voxtype setup` and first run, deciding Omarchy by
/// its public commands (`omarchy-models` or `omarchy`) or shell context.
pub fn new_config_content() -> String {
    generated_config_content(
        crate::llm::omarchy::is_omarchy_install()
            || crate::setup::omarchy::Context::from_env().is_omarchy(),
    )
}

pub fn default_config_content() -> String {
    #[cfg(target_os = "macos")]
    {
        DEFAULT_CONFIG
            .replace("key = \"SCROLLLOCK\"", "key = \"FN\"")
            .replace(
                "# Common choices: SCROLLLOCK, PAUSE, RIGHTALT, F13-F24",
                "# Common choices: FN, RIGHTALT, F13-F20",
            )
            .replace(
                "# Use `evtest` to find key names for your keyboard",
                "# FN (Globe key) works on Apple/Magic Keyboards; use F13-F20 on third-party keyboards",
            )
    }
    #[cfg(not(target_os = "macos"))]
    {
        DEFAULT_CONFIG.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, VadBackend};
    use crate::text::TextProcessor;

    #[test]
    fn an_omarchy_install_gets_omarchy_summaries_in_a_new_config() {
        let config: Config = toml::from_str(&generated_config_content(true))
            .expect("the Omarchy template must be valid TOML");
        assert_eq!(config.meeting.summary.backend, "omarchy");
        assert!(config.meeting.enabled);
        assert!(config.meeting.summary.llm().is_some());
        // Cleanup through the model stays off unless chosen.
        assert!(config.output.active_post_process().is_none());

        let elsewhere: Config = toml::from_str(&generated_config_content(false)).unwrap();
        assert_eq!(elsewhere.meeting.summary.backend, "disabled");
        assert_eq!(generated_config_content(false), default_config_content());
    }

    /// An existing config is never rewritten: one without the key keeps
    /// the old default, on Omarchy or not.
    #[test]
    fn an_existing_config_keeps_its_summary_backend() {
        for existing in [
            "[meeting]\nenabled = true\n",
            "[meeting.summary]\nbackend = \"local\"\n",
            "",
        ] {
            let config: Config = toml::from_str(existing).unwrap();
            assert_ne!(config.meeting.summary.backend, "omarchy", "{existing}");
        }
        let config: Config = toml::from_str("[meeting.summary]\nbackend = \"local\"\n").unwrap();
        assert_eq!(config.meeting.summary.backend, "local");
        assert!(config.meeting.summary.llm().is_none());
    }

    #[test]
    fn generated_config_enables_conservative_first_run_features() {
        let config: Config = toml::from_str(&default_config_content())
            .expect("the generated config template must be valid TOML");

        assert_eq!(config.engine, crate::config::TranscriptionEngine::Parakeet);
        assert_eq!(config.model_name(), "parakeet-ultra-Q4_K_M.gguf");

        assert!(config.text.filter_filler_words);
        assert!(config.text.repair_sentence_breaks);
        assert!(config.text.format_numbers);
        assert!(!config.text.collapse_restarts);
        assert!(!config.text.spoken_punctuation);

        assert!(config.vad.enabled);
        assert_eq!(config.vad.backend, VadBackend::Energy);
        assert_eq!(config.vad.threshold, 0.5);
        assert_eq!(config.vad.min_speech_duration_ms, 100);

        assert!(config.output.notification.on_no_speech);
        assert!(config.output.notification.show_edits);

        assert!(config.meeting.enabled, "new installs get meeting mode");
        assert!(config.history.enabled, "new installs get dictation history");
        assert!(!config.history.paused);
        assert!(!config.history.record_window_title);
        assert_eq!(config.history.retention_days, 30);
        assert!(config.audio.dead_input.enabled);
        assert_eq!(config.audio.dead_input.window_ms, 5_000);
        assert_eq!(config.audio.dead_input.threshold_dbfs, -100.0);
    }

    #[test]
    fn shipped_reference_template_uses_the_same_first_run_choices() {
        let config: Config = toml::from_str(include_str!("../../config/default.toml"))
            .expect("config/default.toml must be valid TOML");

        assert!(config.text.filter_filler_words);
        assert!(config.text.repair_sentence_breaks);
        assert!(config.text.format_numbers);
        assert!(!config.text.collapse_restarts);
        assert!(config.vad.enabled);
        assert_eq!(config.vad.backend, VadBackend::Energy);
        // This file is installed as /etc/voxtype/config.toml, which users
        // without their own config already run on. Turning meetings on here
        // would flip them on upgrade; they get the tray offer instead.
        assert!(!config.meeting.enabled);
        // Same reason: history must never start on an upgrade.
        assert!(!config.history.enabled);
        assert!(config.audio.dead_input.enabled);
        assert_eq!(config.audio.dead_input.window_ms, 5_000);
        assert_eq!(config.audio.dead_input.threshold_dbfs, -100.0);
    }

    #[test]
    fn existing_partial_configs_keep_compatibility_defaults() {
        let config: Config = toml::from_str(
            r#"
                [hotkey]
                key = "F13"
            "#,
        )
        .expect("an old partial config must still parse");

        assert_eq!(config.engine, crate::config::TranscriptionEngine::Whisper);
        assert_eq!(config.model_name(), "base.en");
        assert!(!config.text.repair_sentence_breaks);
        assert!(!config.text.format_numbers);
        assert!(!config.text.collapse_restarts);
        assert!(!config.vad.enabled);
        assert_eq!(config.vad.backend, VadBackend::Auto);
        assert!(!config.meeting.enabled, "upgrades keep meeting mode off");
        assert!(
            !config.history.enabled,
            "upgrades never start writing dictations to disk"
        );
        assert!(
            config.meeting.offer_enable,
            "and get the tray offer instead"
        );
    }

    #[test]
    fn an_omarchy_install_prefills_curated_replacements_only_on_fresh_configs() {
        let omarchy_toml = generated_config_content(true);
        let config: Config =
            toml::from_str(&omarchy_toml).expect("the Omarchy template must be valid TOML");

        for (from, to) in [
            ("oh marky", "Omarchy"),
            ("oh marchy", "Omarchy"),
            ("omar g", "Omarchy"),
            ("omar key", "Omarchy"),
            ("omarchi", "Omarchy"),
            ("omarchie", "Omarchy"),
            ("omarchibot", "Omarchy Bot"),
            ("hyperland", "Hyprland"),
            ("hyper land", "Hyprland"),
            ("quick shell", "Quickshell"),
            ("vox type", "Voxtype"),
            ("voxtape", "Voxtype"),
            ("vox tape", "Voxtype"),
            ("moxta", "Voxtype"),
        ] {
            assert_eq!(
                config.text.replacements.get(from).map(String::as_str),
                Some(to),
                "missing Omarchy replacement {from:?} -> {to:?}"
            );
        }

        // Aggressive stems and real names stay out of the defaults.
        for omitted in ["marchi", "marchie", "marchy", "omari", "omachi"] {
            assert!(
                !config.text.replacements.contains_key(omitted),
                "overly broad key {omitted:?} should not be prefilled"
            );
        }

        let processor = TextProcessor::new_for_language(&config.text, Some("en"));
        assert_eq!(
            processor.process("I use oh marky with hyperland, quick shell, and vox tape."),
            "I use Omarchy with Hyprland, Quickshell, and Voxtype."
        );
        // Normal prose is untouched.
        assert_eq!(
            processor.process("Omari visited Marchi in Omachi."),
            "Omari visited Marchi in Omachi."
        );

        // Non-Omarchy fresh installs keep an empty replacement table.
        let elsewhere: Config = toml::from_str(&generated_config_content(false)).unwrap();
        assert!(elsewhere.text.replacements.is_empty());

        // Existing configs without [text.replacements] or with custom entries
        // are never implicitly populated.
        let existing_empty: Config =
            toml::from_str("[text]\nspoken_punctuation = false\n").unwrap();
        assert!(existing_empty.text.replacements.is_empty());

        let existing_custom: Config =
            toml::from_str("[text.replacements]\n\"oh marky\" = \"custom\"\n").unwrap();
        assert_eq!(existing_custom.text.replacements.len(), 1);
        assert_eq!(
            existing_custom
                .text
                .replacements
                .get("oh marky")
                .map(String::as_str),
            Some("custom")
        );

        // Individual prefilled entries can be deleted via config_set::unset_key.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, &omarchy_toml).unwrap();
        let out = crate::config_set::unset_key(path.clone(), "text.replacements.oh marky").unwrap();
        assert!(out.changed);
        let reloaded: Config = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!reloaded.text.replacements.contains_key("oh marky"));
        assert_eq!(
            reloaded
                .text
                .replacements
                .get("hyperland")
                .map(String::as_str),
            Some("Hyprland")
        );
    }

    #[test]
    fn generated_cleanup_defaults_preserve_representative_prose() {
        let config: Config = toml::from_str(&default_config_content()).unwrap();
        let processor = TextProcessor::new_for_language(&config.text, Some("en"));

        let prose = "What we need is a switch. No one knows. We shipped it. iPhone users benefit. Version one point two point three.";
        assert_eq!(processor.process(prose), prose);

        let cleaned = processor.process("Um, one of the things we need costs twenty five dollars.");
        #[cfg(feature = "itn")]
        assert_eq!(cleaned, "One of the things we need costs $25.");
        // Without the optional number formatter, filler/casing cleanup still
        // runs, but spoken quantities must not pretend ITN was compiled in.
        #[cfg(not(feature = "itn"))]
        assert_eq!(
            cleaned,
            "One of the things we need costs twenty five dollars."
        );
    }
}
