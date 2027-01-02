#compdef voxtype

autoload -U is-at-least

_voxtype() {
    typeset -A opt_args
    typeset -a _arguments_options
    local ret=1

    if is-at-least 5.2; then
        _arguments_options=(-s -S -C)
    else
        _arguments_options=(-s -C)
    fi

    local context curcontext="$curcontext" state line
    _arguments "${_arguments_options[@]}" : \
'-c+[Path to config file]:FILE:_files' \
'--config=[Path to config file]:FILE:_files' \
'--tray=[Native Linux tray (enabled by default). Use --tray=false to disable]::TRAY:(true false)' \
'--omarchy-link-settings-plugin=[On Omarchy, link the packaged Settings panel on daemon start (enabled by default). Use --omarchy-link-settings-plugin=false to opt out]::BOOL:(true false)' \
'--model=[Override transcription model]:MODEL:_default' \
'--engine=[Override transcription engine]:ENGINE:_default' \
'--source=[Dictate with the local or the cloud setup]:SOURCE:(local cloud)' \
'--local-engine=[Engine of the local setup]:ENGINE:_default' \
'--cloud-engine=[Engine of the cloud setup]:ENGINE:_default' \
'--streaming-recovery=[Recover lost streaming dictation with the configured batch backend (enabled by default). Use --streaming-recovery=false to disable]::BOOL:(true false)' \
'--streaming-stop-timeout-secs=[Maximum seconds (1-120, built-in default 30) to wait for a streaming backend to finish after stop before recovering the dictation]:SECS:_default' \
'--streaming-commit=[When streamed text is output\: live types each segment as you speak (no post-processing); on_stop transcribes live but types nothing until you stop, then processes, post-processes and outputs the whole transcript once (or use VOXTYPE_STREAMING_COMMIT env var)]:WHEN:(live on_stop)' \
'--streaming-preview-file=[Mirror what a streaming session has heard so far to this file, for an OSD or status bar; "auto" is \$XDG_RUNTIME_DIR/voxtype/live_text (or use VOXTYPE_STREAMING_PREVIEW_FILE env var)]:PATH:_default' \
'--streaming-final-pass=[With --streaming-commit on_stop\: transcribe the whole recording again on stop with the engine'\''s batch path, and output that instead of the streamed text (or use VOXTYPE_STREAMING_FINAL_PASS env var). Use --streaming-final-pass=false to output the streamed text]::BOOL:(true false)' \
'--gguf-model=[GGUF checkpoint path for the shared native engine]:FILE:_default' \
'--gguf-architecture=[Expected GGUF general.architecture value]:ARCH:_default' \
'--gguf-language=[Language hint for the selected GGUF checkpoint]:LANG:_default' \
'--gguf-backend=[transcribe.cpp backend\: auto, cpu, cpu_accel, vulkan, metal, cuda, or rocm]:BACKEND:_default' \
'--language=[Language for the active engine (e.g., en, fr, auto, or for Whisper\: en,fr,de)]:LANG:_default' \
'--threads=[Number of CPU threads for inference]:N:_default' \
'--gpu-device=[GPU device index for multi-GPU systems (e.g., 1 for discrete GPU)]:INDEX:_default' \
'--secondary-model=[Secondary model for difficult audio (used with --model-modifier)]:MODEL:_default' \
'--initial-prompt=[Initial prompt to provide context for transcription]:PROMPT:_default' \
'--whisper-mode=[Whisper execution mode\: local, remote, or cli]:MODE:_default' \
'--remote-endpoint=[Remote server endpoint URL (for remote whisper mode)]:URL:_default' \
'--remote-provider=[Hosted provider preset for remote mode\: fills in the endpoint, model and API key variable (e.g. GROQ_API_KEY). Explicit --remote-* flags win]:PROVIDER:(groq openai together mistral aiapi_network)' \
'--remote-path=[Request path appended to the remote endpoint, for servers that don'\''t use the OpenAI paths (e.g. /inference for a stock whisper.cpp server)]:PATH:_default' \
'--remote-model=[Model name to send to remote server]:MODEL:_default' \
'--remote-api-key=[API key for remote server (or use VOXTYPE_WHISPER_API_KEY env var)]:KEY:_default' \
'--remote-api-key-file=[File holding the remote API key, so it stays out of config.toml and shell history]:FILE:_default' \
'--remote-timeout-secs=[Timeout in seconds for remote transcription requests (default\: 30)]:SECS:_default' \
'--remote-send-auto-language=[Send language=auto explicitly when language is "auto" (needed by whisper.cpp'\''s server, rejected by OpenAI). Use --remote-send-auto-language=false to override a config or env setting]::BOOL:(true false)' \
'--remote-audio-format=[Audio format uploaded to a remote server\: wav (default) or opus]:FORMAT:(wav opus)' \
'--remote-opus-bitrate-kbps=[Ogg Opus bitrate in kbps for remote uploads (default\: 32)]:KBPS:_default' \
'--soniox-api-key=[API key for Soniox (or use SONIOX_API_KEY env var)]:KEY:_default' \
'--soniox-region=[Soniox data-residency region of your API key'\''s project\: us, eu, jp, in (or use VOXTYPE_SONIOX_REGION env var)]:REGION:(us eu jp in)' \
'--deepgram-api-key-file=[File holding the Deepgram API key (or use VOXTYPE_DEEPGRAM_API_KEY_FILE). DEEPGRAM_API_KEY or VOXTYPE_DEEPGRAM_API_KEY, when set, take precedence]:PATH:_default' \
'--xai-api-key-file=[File holding the xAI API key (or use VOXTYPE_XAI_API_KEY_FILE). XAI_API_KEY or VOXTYPE_XAI_API_KEY, when set, take precedence]:PATH:_default' \
'--xai-endpoint=[xAI speech-to-text endpoint (or use VOXTYPE_XAI_ENDPOINT). Default\: https\://api.x.ai/v1/stt]:URL:_default' \
'--xai-format=[Enable xAI inverse text normalization / formatting (or use VOXTYPE_XAI_FORMAT). Use --xai-format=false to disable]::BOOL:(true false)' \
'--xai-timeout-secs=[Timeout in seconds for xAI speech-to-text requests (or use VOXTYPE_XAI_TIMEOUT_SECS)]:SECS:_default' \
'--assemblyai-api-key-file=[File holding the AssemblyAI API key (or use VOXTYPE_ASSEMBLYAI_API_KEY_FILE). ASSEMBLYAI_API_KEY or VOXTYPE_ASSEMBLYAI_API_KEY, when set, take precedence]:PATH:_default' \
'--assemblyai-cleanup=[Type AssemblyAI'\''s cleaned-up transcript (true, the default) or the words as spoken (false) (or use VOXTYPE_ASSEMBLYAI_CLEANUP)]:BOOL:(true false)' \
'--assemblyai-endpoint=[AssemblyAI Dictation API endpoint (or use VOXTYPE_ASSEMBLYAI_ENDPOINT). Default\: https\://dictation.assemblyai.com/v1/transcribe]:URL:_default' \
'--assemblyai-timeout-secs=[Timeout in seconds for AssemblyAI requests (or use VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS)]:SECS:_default' \
'--assemblyai-stt-prompt=[Context for AssemblyAI'\''s transcription, such as the topic or how names are spelled, up to 6000 characters (or use VOXTYPE_ASSEMBLYAI_STT_PROMPT)]:TEXT:_default' \
'--assemblyai-llm-instruction=[Replace AssemblyAI'\''s default cleanup task, e.g. "Rewrite as a bulleted list" (or use VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION)]:TEXT:_default' \
'--assemblyai-rewrite-mode=[How AssemblyAI cleans up the transcript\: smart (its default) or fast (or use VOXTYPE_ASSEMBLYAI_REWRITE_MODE)]:MODE:(smart fast)' \
'--elevenlabs-api-key-file=[File holding the ElevenLabs API key (or use VOXTYPE_ELEVENLABS_API_KEY_FILE). ELEVENLABS_API_KEY or VOXTYPE_ELEVENLABS_API_KEY, when set, take precedence]:PATH:_default' \
'--elevenlabs-region=[ElevenLabs API region]:REGION:(global us eu india singapore)' \
'--elevenlabs-language=[Language hint for ElevenLabs (ISO 639-1 or ISO 639-3)]:LANG:_default' \
'--elevenlabs-secondary-languages=[Additional language hints for ElevenLabs mixed-language speech (comma-separated, e.g., ru,de)]:LANGS:_default' \
'--elevenlabs-mode=[ElevenLabs dictation mode\: batch, realtime, or partials]:MODE:(batch realtime partials)' \
'--elevenlabs-model=[ElevenLabs model for batch transcription (e.g., scribe_v3)]:MODEL:_default' \
'--elevenlabs-realtime-model=[ElevenLabs model for realtime and partials modes (e.g., scribe_v3_live)]:MODEL:_default' \
'--elevenlabs-commit-strategy=[When ElevenLabs commits realtime segments\: vad or manual]:STRATEGY:(vad manual)' \
'--elevenlabs-vad-silence-threshold-secs=[Seconds of silence before ElevenLabs commits a realtime segment]:SECS:_default' \
'--voxtype-cloud-timeout-secs=[Seconds Voxtype Cloud waits for one request (default 180, or use VOXTYPE_CLOUD_TIMEOUT_SECS)]:SECS:_default' \
'--hotkey=[Override hotkey (e.g., SCROLLLOCK, PAUSE, F13, MEDIA, WEV_234, EVTEST_226)]:KEY:_default' \
'--cancel-key=[Cancel key for aborting recording or transcription (e.g., ESC, BACKSPACE, F12)]:KEY:_default' \
'--paste-last-key=[Key that pastes the last dictation again (e.g., CTRL+ALT+V, F9); needs history on]:KEY:_default' \
'--model-modifier=[Modifier key for secondary model selection (e.g., LEFTSHIFT)]:KEY:_default' \
'--audio-device=[Audio input device name (or "default" for system default)]:DEVICE:_default' \
'--max-duration=[Maximum recording duration in seconds (safety limit)]:SECS:_default' \
'--duck-media-volume=[Percent of its current amplitude ducked media keeps (50 = half, -6 dB)]:PERCENT:_default' \
'--duck-media-fade-ms=[Milliseconds to fade ducked media down and back up (0 = instant)]:MS:_default' \
'--dead-input-window=[Milliseconds of all-zero microphone input before the recording is stopped]:MS:_default' \
'--dead-input-threshold=[Microphone level, in dBFS, that ends the silent-input check early]:DBFS:_default' \
'--restore-clipboard-delay-ms=[Delay in milliseconds after paste before restoring clipboard (default\: 200)]:MS:_default' \
'--driver=[Output driver order (comma-separated)]:DRIVERS:_default' \
'--paste-keys=[Keystroke for paste mode (e.g., ctrl+v, shift+insert, ctrl+shift+v), or "auto" (the default) for ctrl+v in GUI apps and --paste-keys-terminal in terminals]:KEYS:_default' \
'--paste-keys-terminal=[Keystroke for paste mode when the focused window is a terminal (default\: ctrl+shift+v; detected on Hyprland, Sway and niri)]:KEYS:_default' \
'--file-path=[File path for file output mode]:PATH:_files' \
'--file-mode=[File write mode\: overwrite or append]:MODE:_default' \
'--pre-type-delay=[Delay before typing starts (ms), helps prevent first character drop]:MS:_default' \
'--wtype-delay=[DEPRECATED\: Use --pre-type-delay instead]:MS:_default' \
'--type-delay=[Delay between typed characters in milliseconds (0 = fastest)]:MS:_default' \
'--dotool-xkb-layout=[Keyboard layout for dotool (e.g., de, fr)]:LAYOUT:_default' \
'--dotool-xkb-variant=[Keyboard layout variant for dotool (e.g., nodeadkeys)]:VARIANT:_default' \
'--uinput-xkb-layout=[Layout assigned to the Voxtype virtual keyboard (native uinput driver)]:LAYOUT:_default' \
'--uinput-xkb-variant=[Variant assigned to the Voxtype virtual keyboard (native uinput driver)]:VARIANT:_default' \
'--uinput-ready-command=[Device readiness hook; receives the compiled native XKB keymap on stdin]:COMMAND:_default' \
'--eitype-xkb-layout=[Keyboard layout for eitype (e.g., de, ru, us). Passed as \`-l <LAYOUT>\`. Overrides any layout derived from the transcribed language]:LAYOUT:_default' \
'--eitype-xkb-variant=[Keyboard layout variant for eitype (e.g., dvorak, colemak)]:VARIANT:_default' \
'--pre-output-command=[Command to run before typing output (e.g., compositor submap switch)]:CMD:_default' \
'--post-output-command=[Command to run after typing output (e.g., reset compositor submap)]:CMD:_default' \
'--pre-recording-command=[Command to run when recording starts (e.g., switch to compositor submap)]:CMD:_default' \
'--modifier-release-timeout-ms=[Maximum milliseconds to wait for modifier release before falling back to clipboard]:MS:_default' \
'--lard-model-path=[Local LARD VXDF model file (never downloaded at startup)]:FILE:_files' \
'--text-language=[Language you dictate in, for text cleanup (e.g. en, en-US, pt-BR, auto)]:LANG:_default' \
'--append-text=[Text to append after each transcription (e.g., " " for trailing space)]:TEXT:_default' \
'--vad-threshold=[VAD speech detection threshold (0.0-1.0, default\: 0.5). Lower = more sensitive, Higher = less sensitive]:THRESHOLD:_default' \
'--vad-backend=[VAD backend\: auto, energy, whisper]:BACKEND:_default' \
'--vad-min-speech-ms=[Minimum speech duration in milliseconds for VAD]:MS:_default' \
'--post-process-backend=[Dictation cleanup backend\: command, omarchy or openai (models add ~2-6 s per dictation)]:BACKEND:(command omarchy openai)' \
'--post-process-model=[Model for the post-process model backend (Omarchy recipe or model id)]:MODEL:_default' \
'--post-process-url=[Server URL for the openai post-process backend, including /v1]:URL:_default' \
'--post-process-api-key-file=[File holding the API key for the openai post-process backend]:FILE:_default' \
'--post-process-prompt=[Instructions for the post-process model backend (replaces the built-in prompt)]:TEXT:_default' \
'--post-process-reasoning-effort=[Reasoning effort for the openai post-process backend (e.g. none, minimal, low)]:EFFORT:_default' \
'--summary-backend=[Meeting summary backend\: disabled, local, remote, omarchy, openai]:BACKEND:(disabled agent local remote omarchy openai)' \
'--summary-omarchy-model=[Omarchy recipe for the omarchy summary backend (default\: last started)]:RECIPE:_default' \
'--summary-openai-url=[Server URL for the openai summary backend, including /v1]:URL:_default' \
'--summary-openai-model=[Model id for the openai summary backend]:MODEL:_default' \
'--summary-openai-api-key-file=[File holding the API key for the openai summary backend]:FILE:_default' \
'--history=[Record dictations to history. Use --history=false to turn it off for this run]::BOOL:(true false)' \
'--history-paused=[Pause history\: nothing dictated is written until resumed]::BOOL:(true false)' \
'--history-retention-days=[Days of history to keep (0 keeps it forever; default 30)]:DAYS:_default' \
'--history-exclude-apps=[Comma-separated apps never recorded to history]:APPS:_default' \
'--history-record-app=[Record which app each dictation went to (default true)]::BOOL:(true false)' \
'--history-record-window-title=[Also record the focused window'\''s title (default false)]::BOOL:(true false)' \
'--api=[Serve the OpenAI-compatible speech-to-text API from the daemon. Use --api=false to turn it off for this run]::BOOL:(true false)' \
'--api-host=[Address the local API listens on (default 127.0.0.1)]:ADDR:_default' \
'--api-port=[TCP port the local API listens on (default 8573)]:PORT:_default' \
'--api-max-upload-mb=[Largest upload the local API accepts, in MB (default 25)]:MB:_default' \
'--api-max-audio-secs=[Longest audio the local API transcribes, in seconds (default 600)]:SECS:_default' \
'--api-max-queued-requests=[Local API requests that may wait for a busy model (default 4)]:N:_default' \
'--api-key-file=[File holding the bearer key local API clients must send]:FILE:_default' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'*-v[Increase verbosity (-v = debug, -vv = trace). Dictated text is only logged from debug up]' \
'*--verbose[Increase verbosity (-v = debug, -vv = trace). Dictated text is only logged from debug up]' \
'-q[Quiet mode (errors only)]' \
'--quiet[Quiet mode (errors only)]' \
'(--no-local-fallback)--local-fallback[Fall back to \[dictation\] local_engine on transient cloud failures]' \
'(--local-fallback)--no-local-fallback[Disable cloud-to-local fallback (overrides \[dictation\] local_fallback)]' \
'(--no-fallback-on-empty)--fallback-on-empty[Also fall back locally when a cloud provider returns an empty transcript]' \
'(--fallback-on-empty)--no-fallback-on-empty[Do not fall back on empty cloud transcripts (overrides \[dictation\] fallback_on_empty)]' \
'--gguf-streaming[Request native GGUF streaming (currently rejected explicitly)]' \
'--translate[Translate non-English speech to English]' \
'--gpu-isolation[Run transcription in a subprocess to release GPU memory after each recording]' \
'--gpu-required[Fail instead of transcribing on the CPU when a GPU build finds no GPU]' \
'--on-demand-loading[Load model on-demand when recording starts instead of keeping it loaded]' \
'--eager-processing[Enable eager input processing (transcribe chunks while recording continues)]' \
'--no-whisper-context-optimization[Disable context window optimization for short recordings]' \
'--flash-attention[Enable flash attention for reduced GPU memory usage and faster inference]' \
'--remote-fallback[Transcribe locally with \[whisper\] model when the remote server is unreachable (connection, timeout, 5xx, 408, 429), instead of failing]' \
'(--elevenlabs-verbatim)--elevenlabs-no-verbatim[Remove provider-detected filler words, false starts, and disfluencies]' \
'(--elevenlabs-no-verbatim)--elevenlabs-verbatim[Preserve filler words, false starts, and disfluencies]' \
'--voxtype-cloud-allow-custom-endpoint[Let Voxtype Cloud use a \[voxtype-cloud\] endpoint other than https\://api.voxtype.io. That server receives your license key, so only use this for one you trust (or use VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT=1)]' \
'--toggle[Use toggle mode (press to start/stop) instead of push-to-talk (hold to record)]' \
'--no-hotkey[Disable built-in hotkey detection (use compositor keybindings instead)]' \
'--audio-feedback[Enable audio feedback sounds (beeps when recording starts/stops)]' \
'(--audio-feedback)--no-audio-feedback[Disable audio feedback sounds]' \
'--keep-failed-recordings[Keep the audio of a recording whose transcription failed (default)]' \
'(--keep-failed-recordings)--no-keep-failed-recordings[Don'\''t keep the audio of a recording whose transcription failed]' \
'--pause-media[Pause MPRIS media players during recording]' \
'--duck-media[Lower active media volume during recording instead of pausing it]' \
'--dead-input-check[Stop a recording when the microphone delivers only exact digital silence]' \
'(--dead-input-check)--no-dead-input-check[Keep recording even when the microphone delivers only digital silence]' \
'--wait-for-device[Wait for input device warm-up before signaling recording start (overrides a config that disables it; on by default)]' \
'(--wait-for-device)--no-wait-for-device[Start immediately without waiting for input device warm-up]' \
'--clipboard[Force clipboard mode (don'\''t try to type)]' \
'--paste[Force paste mode (clipboard + Ctrl+V)]' \
'--restore-clipboard[Restore clipboard after paste mode]' \
'--auto-submit[Auto-submit (press Enter) after outputting transcribed text]' \
'(--auto-submit)--no-auto-submit[Disable auto-submit (overrides config auto_submit = true)]' \
'--fallback-to-clipboard[Fall back to clipboard if typing fails]' \
'(--fallback-to-clipboard)--no-fallback-to-clipboard[Disable clipboard fallback]' \
'--keep-undelivered-text[Keep the text of a transcription that could not be delivered (default)]' \
'(--keep-undelivered-text)--no-keep-undelivered-text[Don'\''t keep the text of a transcription that could not be delivered]' \
'--wtype-shift-prefix[Prefix wtype output with a Shift key press/release]' \
'--wait-for-modifier-release[Wait for modifier keys (Ctrl/Alt/Shift/Super) to be released before typing]' \
'(--wait-for-modifier-release)--no-wait-for-modifier-release[Disable waiting for modifier release (overrides config)]' \
'--lard-disfluency[Enable English-only trained disfluency cleanup (local model required)]' \
'(--lard-disfluency)--no-lard-disfluency[Disable trained disfluency cleanup]' \
'--punctuation-casing[Restore punctuation and casing for plain CTC transcription engines]' \
'(--punctuation-casing)--no-punctuation-casing[Disable punctuation and casing restoration (overrides config)]' \
'--spoken-punctuation[Enable spoken punctuation conversion (e.g., say "period" to get ".")]' \
'(--spoken-punctuation)--no-spoken-punctuation[Disable spoken punctuation conversion (overrides config and environment)]' \
'--collapse-restarts[Collapse repeated starts, stutters, and explicit retractions (off by default)]' \
'(--collapse-restarts)--no-collapse-restarts[Disable restart collapsing (overrides config and environment)]' \
'--repair-sentence-breaks[Repair premature sentence breaks using deterministic rules (off by default)]' \
'(--repair-sentence-breaks)--no-repair-sentence-breaks[Disable sentence-break repair (overrides config and environment)]' \
'--format-numbers[Format dictated quantities, money, and times (off by default; requires itn)]' \
'(--format-numbers)--no-format-numbers[Disable number formatting (overrides config and environment)]' \
'--shift-enter-newlines[Convert newlines to Shift+Enter instead of regular Enter]' \
'(--shift-enter-newlines)--no-shift-enter-newlines[Disable Shift+Enter newlines (overrides config)]' \
'--smart-auto-submit[Enable smart auto-submit (say "submit" to press Enter)]' \
'(--smart-auto-submit)--no-smart-auto-submit[Disable smart auto-submit (overrides config)]' \
'--filter-fillers[Filter common filler words ("uh", "um", "er", ...) from transcribed text]' \
'(--filter-fillers)--no-filter-fillers[Disable filler-word filtering (overrides config)]' \
'--strip-model-punctuation[Remove the punctuation the model adds, keeping spoken punctuation]' \
'(--strip-model-punctuation)--no-strip-model-punctuation[Keep the punctuation the model adds (overrides config)]' \
'--vad[Enable Voice Activity Detection (filter silence before transcription)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'-V[Print version]' \
'--version[Print version]' \
":: :_voxtype_commands" \
"*::: :->voxtype" \
&& ret=0
    case $state in
    (voxtype)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-command-$line[1]:"
        case $line[1] in
            (daemon)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(transcribe)
_arguments "${_arguments_options[@]}" : \
'--engine=[Override transcription engine]:ENGINE:_default' \
'--raw[Treat input as raw 16 kHz mono s16le PCM instead of WAV]' \
'--plain[Print only the processed transcript to stdout (diagnostics go to stderr)]' \
'--output[Deliver the finished transcript through the configured \[output\] driver instead of stdout]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':file -- Path to audio file, or `-` to read from stdin:_files' \
&& ret=0
;;
(dictate)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__dictate_commands" \
"*::: :->dictate" \
&& ret=0

    case $state in
    (dictate)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-dictate-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
'(--stdout --output-mode --file)*--exec=[Execute a command with the finished transcript appended as its last argument]:CMD:_default' \
'--output-mode=[Override \[output\] mode for this dictation (type, clipboard, paste, file)]:MODE:((type\:"Simulate keyboard typing via the configured driver fallback chain"
clipboard\:"Copy transcription to the clipboard"
paste\:"Copy transcription to the clipboard and paste with Ctrl+V"
file\:"Write transcription to a file (configured \[output\] file_path or --file)"))' \
'(--stdout --exec)--file=[Write transcription to this file (implies --output-mode file)]:PATH:_files' \
'--model=[Override transcription model for this dictation]:MODEL:_default' \
'--language=[Override transcription language for this dictation (e.g. en, de, auto)]:LANG:_default' \
'--profile=[Use a named profile from config.toml (engine, model, vocabulary, post-processing)]:NAME:_default' \
'(--exec --output-mode --file)--stdout[Print the finished transcript to stdout instead of typing or pasting]' \
'--foreground[Stay in the foreground instead of detaching a background recorder process]' \
'--no-vad[Disable VAD silence filtering for this dictation]' \
'--no-feedback[Suppress audio feedback cues for this dictation]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(toggle)
_arguments "${_arguments_options[@]}" : \
'(--stdout --output-mode --file)*--exec=[Execute a command with the finished transcript appended as its last argument]:CMD:_default' \
'--output-mode=[Override \[output\] mode for this dictation (type, clipboard, paste, file)]:MODE:((type\:"Simulate keyboard typing via the configured driver fallback chain"
clipboard\:"Copy transcription to the clipboard"
paste\:"Copy transcription to the clipboard and paste with Ctrl+V"
file\:"Write transcription to a file (configured \[output\] file_path or --file)"))' \
'(--stdout --exec)--file=[Write transcription to this file (implies --output-mode file)]:PATH:_files' \
'--model=[Override transcription model for this dictation]:MODEL:_default' \
'--language=[Override transcription language for this dictation (e.g. en, de, auto)]:LANG:_default' \
'--profile=[Use a named profile from config.toml (engine, model, vocabulary, post-processing)]:NAME:_default' \
'(--exec --output-mode --file)--stdout[Print the finished transcript to stdout instead of typing or pasting]' \
'--foreground[Stay in the foreground instead of detaching a background recorder process]' \
'--no-vad[Disable VAD silence filtering for this dictation]' \
'--no-feedback[Suppress audio feedback cues for this dictation]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(cancel)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Print status as JSON\: {"state"\:"recording"|"idle"}]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__dictate__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-dictate-help-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(toggle)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(cancel)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(transcribe-worker)
_arguments "${_arguments_options[@]}" : \
'--model=[Model name or path (passed from parent process)]:MODEL:_default' \
'--language=[Language code (passed from parent process)]:LANGUAGE:_default' \
'--threads=[Number of threads for inference (passed from parent process)]:THREADS:_default' \
'--initial-prompt=[Initial prompt merged with the recording'\''s vocabulary by the parent]:INITIAL_PROMPT:_default' \
'--translate[Enable translation to English (passed from parent process)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(setup)
_arguments "${_arguments_options[@]}" : \
'--model=[Specify which model to download (use with --download). Whisper\: tiny, base, small, medium, large-v3, large-v3-turbo (and .en variants). Parakeet/Cohere/GGUF\: .gguf filenames shown by \`voxtype info models\`]:NAME:_default' \
'--progress-format=[How download progress is reported\: human (curl'\''s progress bar) or json (one NDJSON event per update on stdout, for a GUI to render)]:FORMAT:(human json)' \
'--download[Download model if missing (shorthand for basic setup)]' \
'--quiet[Suppress all output (for scripting/automation)]' \
'--no-post-install[Suppress only "Next steps" instructions]' \
'--activate[Also switch the config to use the model, the way the interactive picker does\: sets \`engine\` and \`<engine>.model\`]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__setup_commands" \
"*::: :->setup" \
&& ret=0

    case $state in
    (setup)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-setup-command-$line[1]:"
        case $line[1] in
            (check)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(systemd)
_arguments "${_arguments_options[@]}" : \
'--uninstall[Uninstall the service instead of installing]' \
'--status[Show service status]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(icons)
_arguments "${_arguments_options[@]}" : \
'--uninstall[Remove the installed theme icons]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(waybar)
_arguments "${_arguments_options[@]}" : \
'--json[Output only the JSON config (for scripting)]' \
'--css[Output only the CSS config (for scripting)]' \
'--install[Install waybar integration (inject config and CSS)]' \
'--uninstall[Uninstall waybar integration (remove config and CSS)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(dms)
_arguments "${_arguments_options[@]}" : \
'--install[Install DMS plugin (create widget directory and QML file)]' \
'--uninstall[Uninstall DMS plugin (remove widget directory)]' \
'--qml[Output only the QML content (for scripting)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(omarchy)
_arguments "${_arguments_options[@]}" : \
'(--replace --remove --restart-shell -y --yes)--status[Show the link state instead of changing anything]' \
'--json[With --status, print the state as JSON]' \
'(--remove)--replace[Replace your own copy or link (backed up, never deleted)]' \
'--remove[Remove voxtype'\''s link (never a copy)]' \
'--restart-shell[Run omarchy-restart-shell afterwards]' \
'-y[Answer yes to prompts (required for --replace without a terminal)]' \
'--yes[Answer yes to prompts (required for --replace without a terminal)]' \
'(--status --replace --remove --restart-shell)--dismiss-copy[Stop offering to replace your copy ("Not now"); --replace clears it]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(model)
_arguments "${_arguments_options[@]}" : \
'--set=[Set a specific model as default (must already be downloaded)]:NAME:_default' \
'--list[List installed models instead of interactive selection]' \
'--restart[Restart the daemon after changing model (use with --set)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(gpu)
_arguments "${_arguments_options[@]}" : \
'--enable[Enable GPU acceleration (auto-detects best backend)]' \
'--disable[Disable GPU acceleration (switch back to CPU)]' \
'--status[Show current backend status]' \
'--retry[Use the GPU again after voxtype turned it off because it crashed there. Voxtype keeps a GPU that crashed it twice in a day off until the graphics driver changes; run this after fixing the cause, then restart the daemon\: systemctl --user restart voxtype]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(remote)
_arguments "${_arguments_options[@]}" : \
'--provider=[Provider preset to switch to]:PROVIDER:(groq openai together mistral aiapi_network)' \
'--list[List the provider presets]' \
'--status[Show the remote configuration and where the API key comes from]' \
'--disable[Switch Whisper back to local transcription (keeps the preset)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(npu)
_arguments "${_arguments_options[@]}" : \
'--enable[Enable NPU acceleration and configure OpenVINO]' \
'--disable[Disable NPU acceleration and revert to Whisper]' \
'--status[Show NPU hardware and configuration status]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(variant)
_arguments "${_arguments_options[@]}" : \
'--to=[Variant binary name (deprecated in 2.0)]:NAME:_default' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(onnx)
_arguments "${_arguments_options[@]}" : \
'--enable[Show 2.0 single-binary migration guidance]' \
'--disable[Switch config to Whisper]' \
'--status[Show current binary and legacy artifact status]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(parakeet)
_arguments "${_arguments_options[@]}" : \
'--enable[]' \
'--disable[]' \
'--status[]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(compositor)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__setup__subcmd__compositor_commands" \
"*::: :->compositor" \
&& ret=0

    case $state in
    (compositor)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-setup-compositor-command-$line[1]:"
        case $line[1] in
            (hyprland)
_arguments "${_arguments_options[@]}" : \
'--uninstall[Uninstall the compositor integration]' \
'--status[Show installation status]' \
'--show[Show config without installing (print to stdout)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(sway)
_arguments "${_arguments_options[@]}" : \
'--uninstall[Uninstall the compositor integration]' \
'--status[Show installation status]' \
'--show[Show config without installing (print to stdout)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(river)
_arguments "${_arguments_options[@]}" : \
'--uninstall[Uninstall the compositor integration]' \
'--status[Show installation status]' \
'--show[Show config without installing (print to stdout)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__setup__subcmd__compositor__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-setup-compositor-help-command-$line[1]:"
        case $line[1] in
            (hyprland)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(sway)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(river)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(first-run)
_arguments "${_arguments_options[@]}" : \
'--language=[Target language code for language-first model recommendation (e.g. en, fr, de, ru, zh, ja, auto)]:CODE:_default' \
'--progress-format=[Download progress\: human, or json for NDJSON events on stdout (the same events as \`voxtype setup --download --progress-format json\`)]:FORMAT:(human json)' \
'(--download)--json[Print the state as JSON\: needs_choice, local_model_ready, cloud_configured, recommended {engine, model, download_bytes, reason}]' \
'--download[Download the recommended model and make it the local setup]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(calibrate)
_arguments "${_arguments_options[@]}" : \
'--phrases=[Custom phrases\: a path to a text file (one phrase per line) or a comma/semicolon-separated list]:PHRASES:_default' \
'--candidates=[Comma-separated candidate list as engine\:model pairs (e.g. whisper\:base.en,parakeet\:parakeet-ultra-Q8_0.gguf)]:LIST:_default' \
'--max-candidates=[Maximum number of candidate models to evaluate (default\: 4)]:N:_default' \
'--timeout-secs=[Per-phrase transcription timeout in seconds (default\: 30)]:SECS:_default' \
'--json[Output the calibration report as JSON (for scripts and settings UIs)]' \
'--dry-run[Measure and display the recommendation without modifying config.toml]' \
'-y[Accept the top recommendation without prompting (ignored with --dry-run)]' \
'--yes[Accept the top recommendation without prompting (ignored with --dry-run)]' \
'--keep-recordings[Keep temporary WAV recordings after calibration finishes (deleted by default)]' \
'--allow-download[Allow downloading shortlisted models that are not yet installed]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(migrate)
_arguments "${_arguments_options[@]}" : \
'(--decline --cleanup --cleanup-binaries)--accept=[Accept an offer by id (parakeet-ultra or format-gguf)]:OFFER:_default' \
'--profile=[Target a specific \[profiles.<NAME>\] section when accepting an offer]:NAME:_default' \
'(--cleanup --cleanup-binaries)--decline=[Keep the current model. With no OFFER, declines every current offer]::OFFER:_default' \
'--progress-format=[Download progress\: human, or json for NDJSON events on stdout (the same events as \`voxtype setup --download --progress-format json\`)]:FORMAT:(human json)' \
'--json[Print migration status (including legacy_artifacts) as JSON]' \
'(--cleanup-binaries)--cleanup[Delete unused 1.x model files from models_dir after confirmation]' \
'--cleanup-binaries[Remove user-writable leftover 1.x binaries/shims/systemd overrides]' \
'--elevate[Also request administrator permission via pkexec to remove unowned root-owned 1.x shims (never touches package-owned or companion files)]' \
'-y[Accept without asking for confirmation (required without a terminal)]' \
'--yes[Accept without asking for confirmation (required without a terminal)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(skill)
_arguments "${_arguments_options[@]}" : \
'--target=[Install for (or remove from) these agents instead of the ones found]:TARGET:(claude agents all)' \
'(--remove)--status[Show where the skill is installed and whether it is current]' \
'--json[With --status, print the state as JSON]' \
'--remove[Remove the skill voxtype installed]' \
'(--status)--force[Replace or remove a copy you edited, or a different skill at the same path, without asking]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(browser-extension)
_arguments "${_arguments_options[@]}" : \
'--browser=[Only this browser; \`all\` writes one for every supported browser whether or not it has a profile yet]:BROWSER:(chrome chromium brave edge vivaldi all)' \
'(--status --uninstall)--install[Write the host manifests (the default)]' \
'(--uninstall)--status[Show which browsers are set up and whether events have arrived]' \
'--json[With --status, print the state as JSON]' \
'--uninstall[Remove the host manifests voxtype wrote]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(vad)
_arguments "${_arguments_options[@]}" : \
'--status[Show VAD model status]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(lard)
_arguments "${_arguments_options[@]}" : \
'(--url)--source=[Install from a local file instead of downloading (must be the pinned model)]:SOURCE:_files' \
'--url=[Download from this HTTPS URL instead of the Voxtype mirror (must serve the pinned model)]:URL:_default' \
'(--source --url)--status[Show the installed model and whether the stage is running, without downloading]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(punctuation)
_arguments "${_arguments_options[@]}" : \
'--status[Show model status without downloading it]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(osd)
_arguments "${_arguments_options[@]}" : \
'--recipe=[Recipe name from --list, or a path to a recipe .toml file]::NAME:_default' \
'--list[List available recipes]' \
'--dry-run[Show what would change without writing config.toml]' \
'(--recipe --list --dry-run --use-auto --dismiss-offer)--status[Show the configured OSD frontend, the one that runs, and why]' \
'--json[With --status, print the state as JSON]' \
'(--recipe --list --dry-run --dismiss-offer)--use-auto[Set osd.frontend = "auto" and clear a dismissed Quickshell offer]' \
'(--recipe --list --dry-run)--dismiss-offer[Dismiss the offer to switch to the Quickshell OSD]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(quickshell)
_arguments "${_arguments_options[@]}" : \
'--target=[Override the install target directory]:DIR:_files' \
'--source=[Override the QML source directory (otherwise auto-detected)]:DIR:_files' \
'--bridge=[Override the source path of the voxtype-audio-bridge binary]:PATH:_files' \
'--bridge-target=[Override the symlink location for voxtype-audio-bridge]:PATH:_files' \
'--force[Overwrite an existing install at the target]' \
'--print-bindings[Skip the file copy; only print the compositor binding examples]' \
'--skip-bridge[Skip installing the voxtype-audio-bridge symlink]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__setup__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-setup-help-command-$line[1]:"
        case $line[1] in
            (check)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(systemd)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(icons)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(waybar)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(dms)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(omarchy)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(model)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(gpu)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(remote)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(npu)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(variant)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(onnx)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(parakeet)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(compositor)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__setup__subcmd__help__subcmd__compositor_commands" \
"*::: :->compositor" \
&& ret=0

    case $state in
    (compositor)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-setup-help-compositor-command-$line[1]:"
        case $line[1] in
            (hyprland)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(sway)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(river)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(first-run)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(calibrate)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(migrate)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(skill)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(browser-extension)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(vad)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(lard)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(punctuation)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(osd)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(quickshell)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(doctor)
_arguments "${_arguments_options[@]}" : \
'--json[Print results as JSON\: {ok, errors, warnings, checks\: \[{id, severity, message, fix}\]}. Severity is "ok", "warn" or "error"; ids such as "transcription.model" are stable for scripts]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(advise)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable JSON output (accepted by every subcommand)]' \
'--show-dismissed[Include dismissed and snoozed suggestions in the report]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__advise_commands" \
"*::: :->advise" \
&& ret=0

    case $state in
    (advise)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-advise-command-$line[1]:"
        case $line[1] in
            (review)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable JSON output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Suggestion id (from `voxtype advise` or `voxtype advise --json`):_default' \
&& ret=0
;;
(apply)
_arguments "${_arguments_options[@]}" : \
'-y[Apply without prompting for confirmation]' \
'--yes[Apply without prompting for confirmation]' \
'--json[Machine-readable JSON output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Suggestion id to apply:_default' \
&& ret=0
;;
(dismiss)
_arguments "${_arguments_options[@]}" : \
'--snooze-days=[Snooze for this many days instead of dismissing permanently]:DAYS:_default' \
'--json[Machine-readable JSON output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Suggestion id to dismiss:_default' \
&& ret=0
;;
(undo)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable JSON output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(benchmark)
_arguments "${_arguments_options[@]}" : \
'--timeout-secs=[Maximum seconds to wait before timing out]:TIMEOUT_SECS:_default' \
'--consent[Confirm consent to run a local synthetic-audio benchmark]' \
'--clear[Delete any previously stored local benchmark results]' \
'--json[Machine-readable JSON output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__advise__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-advise-help-command-$line[1]:"
        case $line[1] in
            (review)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(apply)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(dismiss)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(undo)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(benchmark)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(config)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__config_commands" \
"*::: :->config" \
&& ret=0

    case $state in
    (config)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-config-command-$line[1]:"
        case $line[1] in
            (select-model)
_arguments "${_arguments_options[@]}" : \
'--language=[Explicit GGUF language hint (engine gguf only); omitted preserves a compatible saved hint]:LANGUAGE:_default' \
'--keep-source[Make the model the local setup'\''s without moving \[dictation\] source, so dictation keeps using the cloud when it is on Cloud]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':engine -- Engine to switch to, e.g. parakeet, cohere, whisper, gguf:_default' \
':model -- Installed model of that engine, as `voxtype info models` names it, or a model path:_default' \
&& ret=0
;;
(validate-selection)
_arguments "${_arguments_options[@]}" : \
'--require-idle[Refuse while a running daemon is busy or its idle state cannot be verified]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(set)
_arguments "${_arguments_options[@]}" : \
'--stdin[Read the new value from stdin (trimmed) so secrets stay out of process arguments]' \
'--json[Print the outcome as JSON on stdout\: key, value, path, restart_required, warning, changed. Errors stay on stderr with the same exit codes]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':key -- Dotted config key, e.g. hotkey.mode or audio.feedback.volume:_default' \
'::value -- New value. Booleans accept true/false, 1/0, yes/no, on/off. Omit when passing `--stdin`:_default' \
&& ret=0
;;
(unset)
_arguments "${_arguments_options[@]}" : \
'--json[Print the outcome as JSON on stdout (the \`config set --json\` shape)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':key -- Dotted config key to remove:_default' \
&& ret=0
;;
(rename-profile)
_arguments "${_arguments_options[@]}" : \
'--json[Print the outcome as JSON on stdout\: {"old", "new", "path"}]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':old -- Current profile name:_default' \
':new -- New profile name:_default' \
&& ret=0
;;
(get)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'::key -- Dotted config key. Omit to print every allowlisted key:_default' \
&& ret=0
;;
(schema)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__config__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-config-help-command-$line[1]:"
        case $line[1] in
            (select-model)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(validate-selection)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(set)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(unset)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(rename-profile)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(get)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(schema)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(info)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__info_commands" \
"*::: :->info" \
&& ret=0

    case $state in
    (info)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-info-command-$line[1]:"
        case $line[1] in
            (variants)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(devices)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(models)
_arguments "${_arguments_options[@]}" : \
'--engine=[Restrict output to one engine]:NAME:_default' \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--verify[Also hash installed models against available publisher checksums or recorded manifests. Thorough and slow\: it reads every byte of every model, which is minutes for a full models directory]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(accel)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(engines)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(presets)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(recommend)
_arguments "${_arguments_options[@]}" : \
'--language=[Target language code (e.g. en, fr, de, ru, zh, ja, auto). Defaults to the configured dictation language or \`auto\`]:CODE:_default' \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(styles)
_arguments "${_arguments_options[@]}" : \
'--json[Emit machine-readable JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__info__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-info-help-command-$line[1]:"
        case $line[1] in
            (variants)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(devices)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(models)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(accel)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(engines)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(presets)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(recommend)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(styles)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(keys)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__keys_commands" \
"*::: :->keys" \
&& ret=0

    case $state in
    (keys)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-keys-command-$line[1]:"
        case $line[1] in
            (set)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':engine -- Engine or preset whose key to save (`voxtype keys status` lists them):_default' \
&& ret=0
;;
(remove)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':engine -- Engine or preset whose key file to remove:_default' \
&& ret=0
;;
(check)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':engine -- Engine or preset to check:_default' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'::engine -- One engine only:_default' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__keys__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-keys-help-command-$line[1]:"
        case $line[1] in
            (set)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(remove)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(check)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(osd)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__osd_commands" \
"*::: :->osd" \
&& ret=0

    case $state in
    (osd)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-osd-command-$line[1]:"
        case $line[1] in
            (preview)
_arguments "${_arguments_options[@]}" : \
'--frontend=[OSD frontend to show (default\: \[osd\] frontend)]:FRONTEND:(auto gtk4 native quickshell)' \
'--layout=[Layout preset (Quickshell frontend)]:LAYOUT:(compact wide minimal tile orb pill shell custom)' \
'--position=[Screen anchor]:POSITION:(bottom-center top-center bottom-left bottom-right top-left top-right)' \
'--palette=[Palette source (Quickshell frontend)]:PALETTE:(omarchy fallback package custom)' \
'--width-px=[Surface width in physical pixels]:PX:_default' \
'--height-px=[Surface height in physical pixels]:PX:_default' \
'--margin-px=[Margin from the screen edge in physical pixels]:PX:_default' \
'--opacity=[Background opacity, 0.0 to 1.0]:OPACITY:_default' \
'--gain=[Visual gain applied to the waveform]:GAIN:_default' \
'--duration=[Close the sample after this many seconds; 0 keeps it until it is stopped]:SECS:_default' \
'(--frontend --layout --position --palette --width-px --height-px --margin-px --opacity --gain --duration --probe)--stop[Dismiss the sample on screen without starting another]' \
'(--duration)--probe[Report whether a sample can be shown, and why not when it cannot]' \
'--json[With --probe, print machine-readable JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'::style -- Style name, installed package name, or package path (Quickshell frontend). `voxtype info styles` lists what is installed:_default' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__osd__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-osd-help-command-$line[1]:"
        case $line[1] in
            (preview)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(configure)
_arguments "${_arguments_options[@]}" : \
'--force-package-mode[Render as if installed from a package (for testing source builds)]' \
'--probe-audio-devices[Print detected audio input devices (one per line) and exit. Used internally by the TUI to probe devices in a subprocess, so an ALSA hang or crash during probing can'\''t take the TUI with it]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(settings)
_arguments "${_arguments_options[@]}" : \
'--section=[Open on this section, such as Audio, Output or Profiles]:NAME:_default' \
'--setup=[Open the Engine section on the local or the cloud setup]:SETUP:(local cloud)' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--format=[Output format\: "text" (default) or "json" (for Waybar)]:FORMAT:_default' \
'--icon-theme=[Icon theme for JSON output (emoji, nerd-font, material, phosphor, codicons, omarchy, minimal, dots, arrows, text, or path to custom theme)]:THEME:_default' \
'--follow[Continuously output status changes as JSON (for Waybar exec)]' \
'--extended[Include extended info in JSON (model, device, backend)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(stats)
_arguments "${_arguments_options[@]}" : \
'--lines=[How many recent dictations to list]:LINES:_default' \
'--format=[Output format\: "text" (default) or "json"]:FORMAT:_default' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(record)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__record_commands" \
"*::: :->record" \
&& ret=0

    case $state in
    (record)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-record-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
'--file=[Write transcription to a file Use --file alone to use file_path from config, or --file=path.txt for explicit path]::FILE:_default' \
'--model=[Use a specific model for this transcription (e.g., large-v3-turbo)]:MODEL:_default' \
'--language=[Transcribe this recording in this language (e.g., en, de, auto)]:LANG:_default' \
'--profile=[Use a named profile\: its engine (local, cloud or a name), model, language and streaming, vocabulary and post-processing (e.g., --profile code)]:NAME:_default' \
'(--stdout --type --clipboard --paste --file)*--exec=[With \`--oneshot\`, execute a command with the transcript appended as its last argument]:CMD:_default' \
'--type[Override output mode to simulate keyboard typing]' \
'--clipboard[Override output mode to clipboard only]' \
'--paste[Override output mode to paste (clipboard + Ctrl+V)]' \
'--auto-submit[Auto-submit (press Enter) after this transcription]' \
'(--auto-submit)--no-auto-submit[Disable auto-submit for this transcription (overrides config)]' \
'--shift-enter-newlines[Use Shift+Enter for newlines in this transcription]' \
'(--shift-enter-newlines)--no-shift-enter-newlines[Disable Shift+Enter newlines for this transcription (overrides config)]' \
'--no-osd[Suppress the on-screen display for this recording only]' \
'--no-feedback[Suppress audio feedback tones for this recording only]' \
'(--no-smart-auto-submit)--smart-auto-submit[Enable smart auto-submit for this recording (say "submit" to press Enter)]' \
'(--smart-auto-submit)--no-smart-auto-submit[Disable smart auto-submit for this recording]' \
'(--exec --type --clipboard --paste --file)--stdout[With \`--oneshot\`, print the finished transcript to stdout (runs in foreground)]' \
'--foreground[With \`--oneshot\`, stay in the foreground instead of detaching]' \
'--no-vad[With \`--oneshot\`, disable VAD silence filtering for this recording]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
'--timeout=[With --wait, give up after this many seconds]:SECS:_default' \
'--wait-file=[With --wait, the transcript path to wait on]:FILE:_default' \
'--type[Override output mode to simulate keyboard typing]' \
'--clipboard[Override output mode to clipboard only]' \
'--paste[Override output mode to paste (clipboard + Ctrl+V)]' \
'--wait[Block until the transcription is final instead of returning as soon as the daemon has been signalled]' \
'--json[With --wait, print one JSON object describing the outcome]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(toggle)
_arguments "${_arguments_options[@]}" : \
'--file=[Write transcription to a file Use --file alone to use file_path from config, or --file=path.txt for explicit path]::FILE:_default' \
'--model=[Use a specific model for this transcription (e.g., large-v3-turbo)]:MODEL:_default' \
'--language=[Transcribe this recording in this language (e.g., en, de, auto)]:LANG:_default' \
'--profile=[Use a named profile\: its engine (local, cloud or a name), model, language and streaming, vocabulary and post-processing (e.g., --profile code)]:NAME:_default' \
'(--stdout --type --clipboard --paste --file)*--exec=[With \`--oneshot\`, execute a command with the transcript appended as its last argument]:CMD:_default' \
'--type[Override output mode to simulate keyboard typing]' \
'--clipboard[Override output mode to clipboard only]' \
'--paste[Override output mode to paste (clipboard + Ctrl+V)]' \
'--auto-submit[Auto-submit (press Enter) after this transcription]' \
'(--auto-submit)--no-auto-submit[Disable auto-submit for this transcription (overrides config)]' \
'--shift-enter-newlines[Use Shift+Enter for newlines in this transcription]' \
'(--shift-enter-newlines)--no-shift-enter-newlines[Disable Shift+Enter newlines for this transcription (overrides config)]' \
'--no-osd[Suppress the on-screen display for this recording only]' \
'--no-feedback[Suppress audio feedback tones for this recording only]' \
'(--no-smart-auto-submit)--smart-auto-submit[Enable smart auto-submit for this recording (say "submit" to press Enter)]' \
'(--smart-auto-submit)--no-smart-auto-submit[Disable smart auto-submit for this recording (overrides config)]' \
'(--exec --type --clipboard --paste --file)--stdout[With \`--oneshot\`, print the finished transcript to stdout (runs in foreground)]' \
'--foreground[With \`--oneshot\`, stay in the foreground instead of detaching]' \
'--no-vad[With \`--oneshot\`, disable VAD silence filtering for this recording]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(cancel)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__record__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-record-help-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(toggle)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(cancel)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(meeting)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__meeting_commands" \
"*::: :->meeting" \
&& ret=0

    case $state in
    (meeting)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
'-t+[Meeting title (optional)]:TITLE:_default' \
'--title=[Meeting title (optional)]:TITLE:_default' \
'--engine=[Transcription engine for this meeting (default\: the configured engine). Without --model it uses that engine'\''s configured model]:ENGINE:_default' \
'--model=[Model for this meeting, as \`voxtype info models\` lists it. Its engine is implied, so --engine is optional]:MODEL:_default' \
'--language=[Language hint for this meeting, for engines and checkpoints that take one (multilingual Whisper, Cohere)]:LANGUAGE:_default' \
'--url=[Link to the call, stored with the meeting and shown by \`meeting show\` and exports]:URL:_default' \
'(-t --title)--window-title=[A title taken from the call'\''s window, as call detection gives it. Unlike --title, a title from your calendar replaces it]:TITLE:_default' \
'--diarization=[Diarization backend override for this meeting only]:DIARIZATION:(simple ml hybrid)' \
'--announcement-file=[Audio file (WAV, FLAC or Ogg) to announce with instead of the built-in clip, for your own wording or language. Falls back to \`\[meeting\] announcement_file\` (VOXTYPE_MEETING_ANNOUNCEMENT_FILE)]:FILE:_files' \
'--announcement-voice=[Voice of the built-in announcement for this meeting\: kokoro (built in) or jessica (an ElevenLabs voice, downloaded once; see \`voxtype meeting announcement\`). Falls back to \`\[meeting\] announcement_voice\` (VOXTYPE_MEETING_ANNOUNCEMENT_VOICE)]:VOICE:(kokoro jessica)' \
'--announcement-volume=[How loud the people on the call hear the announcement in this meeting, as a linear gain from 0.0 (silent) to 1.0 (the clip at full level). 0.5 is about 6 dB down; about 0.3 (10 dB down) sounds roughly half as loud. Your own speakers'\'' copy follows your mixer. Falls back to \`\[meeting\] announcement_volume\` (VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME), 0.5 by default]:0.0-1.0:_default' \
'--speaker-names=[Name remote speakers from the voxtype browser extension in this meeting\: auto names them whenever the extension reports who Zoom or Google Meet on the web shows as talking, and does nothing without it; off ignores the extension. Names you give by hand always win. Falls back to \`\[meeting\] speaker_names\` (VOXTYPE_MEETING_SPEAKER_NAMES), auto by default. Set the extension up with \`voxtype setup browser-extension\`]:MODE:(auto off)' \
'--speaker-events=[The browser extension'\''s event file to read in this meeting. Falls back to \`\[meeting\] speaker_events_path\` (VOXTYPE_MEETING_SPEAKER_EVENTS), else meeting-speakers.ndjson in voxtype'\''s runtime directory]:FILE:_files' \
'--announce[Announce the recording when the meeting starts\: "This meeting is being recorded and transcribed with Voxtype", mixed into the call app'\''s microphone so the others on the call hear it, and played on your speakers. Waits up to two minutes for a call app to open the mic; without one it plays only on your speakers, and \`meeting status\` says so. A courtesy, not consent\: you remain responsible for the laws on recording calls]' \
'--no-announce[Do not announce this meeting, whatever the config says]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(pause)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(resume)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(list)
_arguments "${_arguments_options[@]}" : \
'-l+[Maximum number of meetings to show]:LIMIT:_default' \
'--limit=[Maximum number of meetings to show]:LIMIT:_default' \
'--json[Output as JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(export)
_arguments "${_arguments_options[@]}" : \
'-f+[Output format; md and txt also work for markdown and text]:FORMAT:(markdown text json srt vtt)' \
'--format=[Output format; md and txt also work for markdown and text]:FORMAT:(markdown text json srt vtt)' \
'-o+[Output file path (default\: stdout)]:OUTPUT:_files' \
'--output=[Output file path (default\: stdout)]:OUTPUT:_files' \
'--timestamps[Include timestamps in output]' \
'--speakers[Include speaker labels in output]' \
'--metadata[Include metadata header in output]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
&& ret=0
;;
(share)
_arguments "${_arguments_options[@]}" : \
'-f+[How to write it\: md (markdown), txt (text) or html. Email always sends text]:FORMAT:(md markdown txt text html)' \
'--format=[How to write it\: md (markdown), txt (text) or html. Email always sends text]:FORMAT:(md markdown txt text html)' \
'--to=[Where to send it\: clipboard, file, email or command]:TO:(clipboard file email command)' \
'-o+[For --to file\: the file to write, or a folder to write a new file in (default\: \[meeting.share\] folder)]:OUTPUT:_files' \
'--output=[For --to file\: the file to write, or a folder to write a new file in (default\: \[meeting.share\] folder)]:OUTPUT:_files' \
'--command=[For --to command\: the shell command to pipe the share to, instead of \[meeting.share\] command]:COMMAND:_default' \
'--transcript[Include the transcript after the notes]' \
'--preview[Print what would be shared and send nothing]' \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
&& ret=0
;;
(actions)
_arguments "${_arguments_options[@]}" : \
'--send=[Send the items\: todoist or reminder]:TARGET:(todoist reminder)' \
'--pick=[Only these items, by number\: 1,3 or 2-4]:LIST:_default' \
'--in=[For reminders\: minutes until they go off, instead of \[meeting.actions\] remind_in_mins]:MINUTES:_default' \
'--project=[For Todoist\: the project ID to add tasks to, instead of \[meeting.actions\] todoist_project_id (default\: Inbox)]:ID:_default' \
'(--pick --mine)--all[Every item (the default)]' \
'--mine[Only your own items\: owned by You or \[meeting\] my_name]' \
'--resend[Send again items already sent there]' \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
&& ret=0
;;
(show)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
&& ret=0
;;
(delete)
_arguments "${_arguments_options[@]}" : \
'-f[Skip confirmation prompt]' \
'--force[Skip confirmation prompt]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID:_default' \
&& ret=0
;;
(recover)
_arguments "${_arguments_options[@]}" : \
'(--discard)--finish=[Finish this meeting (ID or unique prefix)]:ID:_default' \
'--discard=[Delete this meeting and its folder (ID or unique prefix)]:ID:_default' \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(calendar)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__meeting__subcmd__calendar_commands" \
"*::: :->calendar" \
&& ret=0

    case $state in
    (calendar)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-calendar-command-$line[1]:"
        case $line[1] in
            (set-ics)
_arguments "${_arguments_options[@]}" : \
'--no-check[Save without fetching it first]' \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':link -- The link (https\://, http\:// or webcal\://), or - to read it from stdin:_default' \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-calendar-help-command-$line[1]:"
        case $line[1] in
            (set-ics)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(title)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
':title -- The new title:_default' \
&& ret=0
;;
(label)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
':speaker_id -- Speaker to label\: an ID from the transcript (You, Remote, Remote 1, SPEAKER_00 or just 0), or a name already assigned:_default' \
':label -- Human-readable label to assign:_default' \
&& ret=0
;;
(suggest)
_arguments "${_arguments_options[@]}" : \
'--dry-run[Print decisions only; never show a notification or start a meeting]' \
'--watch[Keep running and print each decision]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(reassign)
_arguments "${_arguments_options[@]}" : \
'--reset[Give the segment back to the speaker the diarizer assigned]' \
'--json[Print the updated segment as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
':segment_id -- The segment to move (its `id` in `meeting show --json`):_default' \
'::speaker -- Speaker to move it to\: an ID, a name, or a new name:_default' \
&& ret=0
;;
(edit)
_arguments "${_arguments_options[@]}" : \
'--reset[Restore the text as transcribed]' \
'--json[Print the updated segment as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
':segment_id -- The segment to correct (its `id` in `meeting show --json`):_default' \
'::text -- The corrected text:_default' \
&& ret=0
;;
(delete-line)
_arguments "${_arguments_options[@]}" : \
'--restore[Bring the line back]' \
'--json[Print the segment as JSON (with "deleted"\: true when hidden)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
':segment_id -- The segment to hide (its `id` in `meeting show --json`):_default' \
&& ret=0
;;
(announcement)
_arguments "${_arguments_options[@]}" : \
'--voice=[Prepare this voice now\: jessica downloads it (once), kokoro is built in and needs nothing]:VOICE:(kokoro jessica)' \
'--json[Output as JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(notice)
_arguments "${_arguments_options[@]}" : \
'--ack[Record that you have read the notice, so it is no longer shown]' \
'--json[Output as JSON\: {"notice", "acknowledged", "acknowledged_at"}]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(notes)
_arguments "${_arguments_options[@]}" : \
'(--set-file)--append=[Add TEXT as a new line at the end of the notes]:TEXT:_default' \
'--set-file=[Replace the notes with the contents of PATH ("-" reads stdin)]:PATH:_files' \
'--json[Print {meeting_id, notes, updated_at} as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
&& ret=0
;;
(annotate)
_arguments "${_arguments_options[@]}" : \
'(--remove)--highlight[Highlight the line, with or without a note]' \
'--remove[Remove the line'\''s annotation]' \
'--json[Print the updated segment as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
':segment_id -- The segment to annotate (its `id` in `meeting show --json`):_default' \
'::text -- The note:_default' \
&& ret=0
;;
(play)
_arguments "${_arguments_options[@]}" : \
'(--at)--segment=[Start at this transcript segment (its \`id\` in \`meeting show --json\`)]:ID:_default' \
'--at=[Start this far into the meeting\: seconds (95), mm\:ss (1\:35) or hh\:mm\:ss]:TIME:_default' \
'--track=[Track to play\: mixed (both sides), mic (you) or loopback (the others)]:TRACK:(mixed mic loopback)' \
'(--status --segment --at)--stop[Stop the playback that is running]' \
'(--segment --at)--status[Report the playback that is running, or the last one]' \
'--json[Print the result as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'::meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
&& ret=0
;;
(search)
_arguments "${_arguments_options[@]}" : \
'-l+[Show at most this many matches]:LIMIT:_default' \
'--limit=[Show at most this many matches]:LIMIT:_default' \
'--speaker=[Only lines spoken by this speaker, as shown in the transcript (case-insensitive). Your \`\[meeting\] my_name\` also finds "You"]:NAME:_default' \
'--since=[Only meetings started on or after this date (2026-11-01) or time (2026-11-01T09\:00\:00Z)]:DATE:_default' \
'--json[Output as JSON instead of human-readable text]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'*::query -- Words to find:_default' \
&& ret=0
;;
(my-name)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON\: {"my_name"\: ..., "suggestion"\: ...}]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(waveform)
_arguments "${_arguments_options[@]}" : \
'--buckets=[How many buckets to split the meeting into (1 to 100000). Each is a whole number of milliseconds, so there can be fewer]:BUCKETS:_default' \
'--json[Print the result as JSON\: {"duration_ms", "bucket_ms", "mic"\: \[...\], "loopback"\: \[...\] or null, "mic_track"}]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
&& ret=0
;;
(view)
_arguments "${_arguments_options[@]}" : \
'--ask-id=[A saved answer to show on the Ask tab]:ASK_ID:_default' \
'--tab=[Tab to open on]:TAB:(transcript notes ask summary)' \
'--ask=[Ask a quick question\: the last five minutes, what the last remote speaker just said, or the action items so far]:ASK:(last-5m last-speaker actions)' \
'--no-open[Do not open the view (with --ask, the answer is a notification)]' \
'(--expand)--minimize[Collapse the view to its pill (opening it as one if it is closed)]' \
'--expand[Expand the pill back to the full view]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'::meeting_id -- Meeting ID (or "latest"); default\: the current or last meeting:_default' \
&& ret=0
;;
(import)
_arguments "${_arguments_options[@]}" : \
'-t+[Meeting title (default\: the file name)]:TITLE:_default' \
'--title=[Meeting title (default\: the file name)]:TITLE:_default' \
'--engine=[Transcription engine (default\: the configured engine)]:ENGINE:_default' \
'--model=[Model, as \`voxtype info models\` lists it; implies its engine]:MODEL:_default' \
'--language=[Language hint for engines that take one]:LANGUAGE:_default' \
'--date=[When the recording started, RFC 3339 (default\: the file'\''s creation_time tag, else its modification time)]:RFC3339:_default' \
'--channels=[How channels map to sides\: \`mono\` (mix them all, the default), or one of mic, loopback or ignore per channel, comma-separated]:MAP:_default' \
'--diarization=[Diarization backend for this import (default\: the configured one)]:DIARIZATION:(simple ml hybrid)' \
'--json[Print progress and the result as JSON lines]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':file -- The recording to import, or a Meeting Recorder meeting folder:_files' \
&& ret=0
;;
(retranscribe)
_arguments "${_arguments_options[@]}" : \
'--engine=[Transcription engine (default\: the configured engine)]:ENGINE:_default' \
'--model=[Model, as \`voxtype info models\` lists it; implies its engine]:MODEL:_default' \
'--language=[Language hint for engines that take one]:LANGUAGE:_default' \
'--diarization=[Diarization backend for this run (default\: the configured one)]:DIARIZATION:(simple ml hybrid)' \
'(--discard-edits)--keep-edits[Carry speaker moves, text corrections and deleted lines over to the new lines they overlap (the default)]' \
'--discard-edits[Drop speaker moves, text corrections and deleted lines]' \
'--json[Print progress and the result as JSON lines]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID, the start of one, or "latest" for the most recent:_default' \
&& ret=0
;;
(summarize)
_arguments "${_arguments_options[@]}" : \
'-f+[Output format\: text, json, or markdown]:FORMAT:_default' \
'--format=[Output format\: text, json, or markdown]:FORMAT:_default' \
'-o+[Output file path (default\: stdout)]:OUTPUT:_files' \
'--output=[Output file path (default\: stdout)]:OUTPUT:_files' \
'--agent=[Agent to use for this summary (claude, codex or pi)]:AGENT:_default' \
'--regenerate[Write a new summary even if the meeting already has one]' \
'(--agent)--local[Use the local model (Ollama) instead of an agent]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
&& ret=0
;;
(ask)
_arguments "${_arguments_options[@]}" : \
'--last=[Only consider the end of the transcript\: 5m, 90s, 1h, 2m30s, or a number of minutes]:DURATION:_default' \
'--agent=[Agent to use for this question (claude, codex or pi)]:AGENT:_default' \
'--json[Print JSON events (one per line) instead of plain text]' \
'--notify[Also show the answer as a desktop notification. Its Open action raises the meeting view on the Ask tab, or runs \[meeting.assistant\] open_command when that is set]' \
'(--agent)--local[Use the local model (Ollama) instead of an agent]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':meeting_id -- Meeting ID (or "latest" for most recent):_default' \
':question -- The question:_default' \
&& ret=0
;;
(watch)
_arguments "${_arguments_options[@]}" : \
'--json[Print the live events as NDJSON instead of drawing the screen]' \
'--levels[Print the microphone and loopback level events as NDJSON (with --json, alongside every other event)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(soundcheck)
_arguments "${_arguments_options[@]}" : \
'--seconds=[How long to run, in seconds (1 to 600)]:SECONDS:_default' \
'--json[Print NDJSON events instead of meters]' \
'(--seconds --json)--stop[Stop a running sound check]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(speaker-host)
_arguments "${_arguments_options[@]}" : \
'--events=[The event file to append to. Falls back to \`\[meeting\] speaker_events_path\` (VOXTYPE_MEETING_SPEAKER_EVENTS)]:FILE:_files' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'*::browser_args -- What the browser passes\: the calling extension'\''s origin, and on some platforms a parent window:_default' \
&& ret=0
;;
(assistant)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__meeting__subcmd__assistant_commands" \
"*::: :->assistant" \
&& ret=0

    case $state in
    (assistant)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-assistant-command-$line[1]:"
        case $line[1] in
            (allow)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':agent -- Agent\: claude, codex or pi:_default' \
&& ret=0
;;
(revoke)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':agent -- Agent\: claude, codex or pi:_default' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON (for the meeting view and Settings panel)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-assistant-help-command-$line[1]:"
        case $line[1] in
            (allow)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(revoke)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(todoist)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__meeting__subcmd__todoist_commands" \
"*::: :->todoist" \
&& ret=0

    case $state in
    (todoist)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-todoist-command-$line[1]:"
        case $line[1] in
            (connect)
_arguments "${_arguments_options[@]}" : \
'--timeout=[Seconds to wait for you to approve]:SECS:_default' \
'--no-browser[Print the address to open instead of opening a browser]' \
'--json[Print JSON events, one per line]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(disconnect)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Output as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-todoist-help-command-$line[1]:"
        case $line[1] in
            (connect)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(disconnect)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-help-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(pause)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(resume)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(list)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(export)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(share)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(actions)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(show)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(delete)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(recover)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(calendar)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar_commands" \
"*::: :->calendar" \
&& ret=0

    case $state in
    (calendar)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-help-calendar-command-$line[1]:"
        case $line[1] in
            (set-ics)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(title)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(label)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(suggest)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(reassign)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(edit)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(delete-line)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(announcement)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(notice)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(notes)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(annotate)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(play)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(search)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(my-name)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(waveform)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(view)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(import)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(retranscribe)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(summarize)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(ask)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(watch)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(soundcheck)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(speaker-host)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(assistant)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant_commands" \
"*::: :->assistant" \
&& ret=0

    case $state in
    (assistant)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-help-assistant-command-$line[1]:"
        case $line[1] in
            (allow)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(revoke)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(todoist)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist_commands" \
"*::: :->todoist" \
&& ret=0

    case $state in
    (todoist)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-meeting-help-todoist-command-$line[1]:"
        case $line[1] in
            (connect)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(disconnect)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(paste-last)
_arguments "${_arguments_options[@]}" : \
'--delay-ms=[Wait this long before typing, so the binding'\''s keys are released]:MS:_default' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(cloud)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__cloud_commands" \
"*::: :->cloud" \
&& ret=0

    case $state in
    (cloud)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-cloud-command-$line[1]:"
        case $line[1] in
            (trial)
_arguments "${_arguments_options[@]}" : \
'-y[Do not ask; the caller has already shown the device ID notice]' \
'--yes[Do not ask; the caller has already shown the device ID notice]' \
'(--no-activate)--bridge[Use the cloud only while the local model downloads]' \
'--no-activate[Start the trial but leave the config unchanged]' \
'--json[Print the result as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--online[Also ask the service for this month'\''s usage]' \
'--json[Print the result as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(device-id)
_arguments "${_arguments_options[@]}" : \
'--json[Print the result as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(plans)
_arguments "${_arguments_options[@]}" : \
'--json[Print the result as JSON]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__cloud__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-cloud-help-command-$line[1]:"
        case $line[1] in
            (trial)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(device-id)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(plans)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(history)
_arguments "${_arguments_options[@]}" : \
'-n+[Number of recent dictations to show]:LIMIT:_default' \
'--limit=[Number of recent dictations to show]:LIMIT:_default' \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--failed[Only unsuccessful dictations]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
":: :_voxtype__subcmd__history_commands" \
"*::: :->history" \
&& ret=0

    case $state in
    (history)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-history-command-$line[1]:"
        case $line[1] in
            (view)
_arguments "${_arguments_options[@]}" : \
'--tui[Explicitly use the terminal viewer]' \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(list)
_arguments "${_arguments_options[@]}" : \
'-n+[How many to show]:N:_default' \
'--limit=[How many to show]:N:_default' \
'--failed[Only dictations that failed, were cancelled or heard no speech]' \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(search)
_arguments "${_arguments_options[@]}" : \
'-n+[Most results to show]:N:_default' \
'--limit=[Most results to show]:N:_default' \
'--since=[Only from this date on (YYYY-MM-DD)]:DATE:_default' \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'*::words -- Words to find:_default' \
&& ret=0
;;
(show)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Entry ID, as `voxtype history` lists it, or `last`:_default' \
&& ret=0
;;
(copy)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
'::id -- Entry ID, or `last`:_default' \
&& ret=0
;;
(paste)
_arguments "${_arguments_options[@]}" : \
'--delay-ms=[Wait this long before typing, to focus the target window]:MS:_default' \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Entry ID, or `last`:_default' \
&& ret=0
;;
(correct)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Entry ID, or `last`:_default' \
':text -- The corrected text:_default' \
&& ret=0
;;
(delete)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':id -- Entry ID, or `last`:_default' \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
'--before=[Only days before this date (YYYY-MM-DD); without it, everything]:DATE:_default' \
'-y[Don'\''t ask for confirmation (required when not on a terminal)]' \
'--yes[Don'\''t ask for confirmation (required when not on a terminal)]' \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(pause)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(resume)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(enable)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(disable)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(rule)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':from -- The word or phrase as Voxtype typed it:_default' \
':to -- What it should be typed as:_default' \
&& ret=0
;;
(retention)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
':days -- Days to keep; 0 keeps everything:_default' \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(reindex)
_arguments "${_arguments_options[@]}" : \
'--json[Machine-readable output (accepted by every subcommand)]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__history__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-history-help-command-$line[1]:"
        case $line[1] in
            (view)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(list)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(search)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(show)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(copy)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(paste)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(correct)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(delete)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(pause)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(resume)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(enable)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(disable)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(rule)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(retention)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(reindex)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(learn)
_arguments "${_arguments_options[@]}" : \
'--from-selection[Read corrected text from the Wayland primary selection (default). Falls back to the clipboard if the selection is empty]' \
'(--from-selection)--from-clipboard[Read corrected text from the clipboard]' \
'(--from-selection --from-clipboard)--from-stdin[Read corrected text from stdin]' \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(check-update)
_arguments "${_arguments_options[@]}" : \
'--oneshot[Zero-daemon one-shot mode for \`record\` and \`status\` (0 MB idle RAM)]' \
'-h[Print help (see more with '\''--help'\'')]' \
'--help[Print help (see more with '\''--help'\'')]' \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help_commands" \
"*::: :->help" \
&& ret=0

    case $state in
    (help)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-command-$line[1]:"
        case $line[1] in
            (daemon)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(transcribe)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(dictate)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__dictate_commands" \
"*::: :->dictate" \
&& ret=0

    case $state in
    (dictate)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-dictate-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(toggle)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(cancel)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(transcribe-worker)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(setup)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__setup_commands" \
"*::: :->setup" \
&& ret=0

    case $state in
    (setup)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-setup-command-$line[1]:"
        case $line[1] in
            (check)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(systemd)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(icons)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(waybar)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(dms)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(omarchy)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(model)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(gpu)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(remote)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(npu)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(variant)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(onnx)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(parakeet)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(compositor)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__setup__subcmd__compositor_commands" \
"*::: :->compositor" \
&& ret=0

    case $state in
    (compositor)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-setup-compositor-command-$line[1]:"
        case $line[1] in
            (hyprland)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(sway)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(river)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(first-run)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(calibrate)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(migrate)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(skill)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(browser-extension)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(vad)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(lard)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(punctuation)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(osd)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(quickshell)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(doctor)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(advise)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__advise_commands" \
"*::: :->advise" \
&& ret=0

    case $state in
    (advise)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-advise-command-$line[1]:"
        case $line[1] in
            (review)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(apply)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(dismiss)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(undo)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(benchmark)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(config)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__config_commands" \
"*::: :->config" \
&& ret=0

    case $state in
    (config)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-config-command-$line[1]:"
        case $line[1] in
            (select-model)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(validate-selection)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(set)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(unset)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(rename-profile)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(get)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(schema)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(info)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__info_commands" \
"*::: :->info" \
&& ret=0

    case $state in
    (info)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-info-command-$line[1]:"
        case $line[1] in
            (variants)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(devices)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(models)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(accel)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(engines)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(presets)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(recommend)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(styles)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(keys)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__keys_commands" \
"*::: :->keys" \
&& ret=0

    case $state in
    (keys)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-keys-command-$line[1]:"
        case $line[1] in
            (set)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(remove)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(check)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(osd)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__osd_commands" \
"*::: :->osd" \
&& ret=0

    case $state in
    (osd)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-osd-command-$line[1]:"
        case $line[1] in
            (preview)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(configure)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(settings)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stats)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(record)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__record_commands" \
"*::: :->record" \
&& ret=0

    case $state in
    (record)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-record-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(toggle)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(cancel)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(meeting)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__meeting_commands" \
"*::: :->meeting" \
&& ret=0

    case $state in
    (meeting)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-meeting-command-$line[1]:"
        case $line[1] in
            (start)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(stop)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(pause)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(resume)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(list)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(export)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(share)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(actions)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(show)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(delete)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(recover)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(calendar)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar_commands" \
"*::: :->calendar" \
&& ret=0

    case $state in
    (calendar)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-meeting-calendar-command-$line[1]:"
        case $line[1] in
            (set-ics)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(title)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(label)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(suggest)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(reassign)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(edit)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(delete-line)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(announcement)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(notice)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(notes)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(annotate)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(play)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(search)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(my-name)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(waveform)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(view)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(import)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(retranscribe)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(summarize)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(ask)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(watch)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(soundcheck)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(speaker-host)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(assistant)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant_commands" \
"*::: :->assistant" \
&& ret=0

    case $state in
    (assistant)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-meeting-assistant-command-$line[1]:"
        case $line[1] in
            (allow)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(revoke)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(todoist)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist_commands" \
"*::: :->todoist" \
&& ret=0

    case $state in
    (todoist)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-meeting-todoist-command-$line[1]:"
        case $line[1] in
            (connect)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(disconnect)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
;;
(paste-last)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(cloud)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__cloud_commands" \
"*::: :->cloud" \
&& ret=0

    case $state in
    (cloud)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-cloud-command-$line[1]:"
        case $line[1] in
            (trial)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(device-id)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(plans)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(history)
_arguments "${_arguments_options[@]}" : \
":: :_voxtype__subcmd__help__subcmd__history_commands" \
"*::: :->history" \
&& ret=0

    case $state in
    (history)
        words=($line[1] "${words[@]}")
        (( CURRENT += 1 ))
        curcontext="${curcontext%:*:*}:voxtype-help-history-command-$line[1]:"
        case $line[1] in
            (view)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(list)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(search)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(show)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(copy)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(paste)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(correct)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(delete)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(clear)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(pause)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(resume)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(enable)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(disable)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(rule)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(retention)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(status)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(reindex)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
(learn)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(check-update)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
(help)
_arguments "${_arguments_options[@]}" : \
&& ret=0
;;
        esac
    ;;
esac
;;
        esac
    ;;
esac
}

(( $+functions[_voxtype_commands] )) ||
_voxtype_commands() {
    local commands; commands=(
'daemon:Run as daemon (default if no command specified)' \
'transcribe:Transcribe an audio file or stdin (\`-\`)' \
'dictate:Zero-daemon one-shot dictation (0 MB idle RAM)' \
'transcribe-worker:Internal\: Worker process for GPU-isolated transcription Reads audio from stdin, writes transcription result to stdout' \
'setup:Setup and installation utilities' \
'doctor:Check that everything voxtype needs is installed and working' \
'advise:Inspect effective settings and suggest configuration improvements' \
'config:Show or modify configuration' \
'info:Inspect runtime/install information' \
'keys:Save, remove or check cloud engines'\'' API keys' \
'osd:On-screen display utilities' \
'configure:Open the interactive configuration TUI' \
'settings:Open the graphical settings' \
'status:Show daemon status (for Waybar/polybar integration)' \
'stats:Show dictation stats (words, WPM) parsed from the journal' \
'record:Control recording from external sources (compositor keybindings, scripts)' \
'meeting:Meeting transcription mode' \
'paste-last:Paste your last dictation again, into the focused window' \
'cloud:Voxtype Cloud\: start the free tier, check credentials and usage' \
'history:Recover, search and manage dictation history' \
'learn:Teach \[text.replacements\] from an edited dictation' \
'check-update:Check for updates' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise_commands] )) ||
_voxtype__subcmd__advise_commands() {
    local commands; commands=(
'review:Preview the exact config changes a suggestion would make without writing' \
'apply:Apply a suggestion to config.toml (preserves comments and saves undo state)' \
'dismiss:Dismiss or snooze a suggestion until its snooze expires or evidence changes' \
'undo:Restore the previous configuration from the last applied suggestion' \
'benchmark:Run an optional local benchmark for resident vs subprocess isolation' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype advise commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__apply_commands] )) ||
_voxtype__subcmd__advise__subcmd__apply_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise apply commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__benchmark_commands] )) ||
_voxtype__subcmd__advise__subcmd__benchmark_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise benchmark commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__dismiss_commands] )) ||
_voxtype__subcmd__advise__subcmd__dismiss_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise dismiss commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help_commands] )) ||
_voxtype__subcmd__advise__subcmd__help_commands() {
    local commands; commands=(
'review:Preview the exact config changes a suggestion would make without writing' \
'apply:Apply a suggestion to config.toml (preserves comments and saves undo state)' \
'dismiss:Dismiss or snooze a suggestion until its snooze expires or evidence changes' \
'undo:Restore the previous configuration from the last applied suggestion' \
'benchmark:Run an optional local benchmark for resident vs subprocess isolation' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype advise help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help__subcmd__apply_commands] )) ||
_voxtype__subcmd__advise__subcmd__help__subcmd__apply_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise help apply commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help__subcmd__benchmark_commands] )) ||
_voxtype__subcmd__advise__subcmd__help__subcmd__benchmark_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise help benchmark commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help__subcmd__dismiss_commands] )) ||
_voxtype__subcmd__advise__subcmd__help__subcmd__dismiss_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise help dismiss commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__advise__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help__subcmd__review_commands] )) ||
_voxtype__subcmd__advise__subcmd__help__subcmd__review_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise help review commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__help__subcmd__undo_commands] )) ||
_voxtype__subcmd__advise__subcmd__help__subcmd__undo_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise help undo commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__review_commands] )) ||
_voxtype__subcmd__advise__subcmd__review_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise review commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__advise__subcmd__undo_commands] )) ||
_voxtype__subcmd__advise__subcmd__undo_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype advise undo commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__check-update_commands] )) ||
_voxtype__subcmd__check-update_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype check-update commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud_commands] )) ||
_voxtype__subcmd__cloud_commands() {
    local commands; commands=(
'trial:Start Voxtype Cloud'\''s free tier on this computer' \
'status:Show the license key'\''s source, the token and the device ID' \
'device-id:Print this computer'\''s device ID and what it is made from' \
'plans:Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype cloud commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__device-id_commands] )) ||
_voxtype__subcmd__cloud__subcmd__device-id_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud device-id commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__help_commands] )) ||
_voxtype__subcmd__cloud__subcmd__help_commands() {
    local commands; commands=(
'trial:Start Voxtype Cloud'\''s free tier on this computer' \
'status:Show the license key'\''s source, the token and the device ID' \
'device-id:Print this computer'\''s device ID and what it is made from' \
'plans:Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype cloud help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__help__subcmd__device-id_commands] )) ||
_voxtype__subcmd__cloud__subcmd__help__subcmd__device-id_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud help device-id commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__cloud__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__help__subcmd__plans_commands] )) ||
_voxtype__subcmd__cloud__subcmd__help__subcmd__plans_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud help plans commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__cloud__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__help__subcmd__trial_commands] )) ||
_voxtype__subcmd__cloud__subcmd__help__subcmd__trial_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud help trial commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__plans_commands] )) ||
_voxtype__subcmd__cloud__subcmd__plans_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud plans commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__status_commands] )) ||
_voxtype__subcmd__cloud__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__cloud__subcmd__trial_commands] )) ||
_voxtype__subcmd__cloud__subcmd__trial_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype cloud trial commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config_commands] )) ||
_voxtype__subcmd__config_commands() {
    local commands; commands=(
'select-model:Switch to an installed model and its engine in one write, without downloading or restarting' \
'validate-selection:Check the active engine/model/backend and acceleration backend without loading audio' \
'set:Set a single configuration value in the on-disk config file' \
'unset:Remove a configuration value, restoring its built-in default' \
'rename-profile:Rename a profile, keeping its settings and the profile modifier keys that name it' \
'get:Print resolved configuration values' \
'schema:Describe every settable configuration key' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype config commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__get_commands] )) ||
_voxtype__subcmd__config__subcmd__get_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config get commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help_commands] )) ||
_voxtype__subcmd__config__subcmd__help_commands() {
    local commands; commands=(
'select-model:Switch to an installed model and its engine in one write, without downloading or restarting' \
'validate-selection:Check the active engine/model/backend and acceleration backend without loading audio' \
'set:Set a single configuration value in the on-disk config file' \
'unset:Remove a configuration value, restoring its built-in default' \
'rename-profile:Rename a profile, keeping its settings and the profile modifier keys that name it' \
'get:Print resolved configuration values' \
'schema:Describe every settable configuration key' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype config help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__get_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__get_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help get commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__rename-profile_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__rename-profile_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help rename-profile commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__schema_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__schema_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help schema commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__select-model_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__select-model_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help select-model commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__set_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__set_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help set commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__unset_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__unset_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help unset commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__help__subcmd__validate-selection_commands] )) ||
_voxtype__subcmd__config__subcmd__help__subcmd__validate-selection_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config help validate-selection commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__rename-profile_commands] )) ||
_voxtype__subcmd__config__subcmd__rename-profile_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config rename-profile commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__schema_commands] )) ||
_voxtype__subcmd__config__subcmd__schema_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config schema commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__select-model_commands] )) ||
_voxtype__subcmd__config__subcmd__select-model_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config select-model commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__set_commands] )) ||
_voxtype__subcmd__config__subcmd__set_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config set commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__unset_commands] )) ||
_voxtype__subcmd__config__subcmd__unset_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config unset commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__config__subcmd__validate-selection_commands] )) ||
_voxtype__subcmd__config__subcmd__validate-selection_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype config validate-selection commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__configure_commands] )) ||
_voxtype__subcmd__configure_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype configure commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__daemon_commands] )) ||
_voxtype__subcmd__daemon_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype daemon commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate_commands] )) ||
_voxtype__subcmd__dictate_commands() {
    local commands; commands=(
'start:Start a zero-daemon recording (loads model while you speak, exits after delivery)' \
'stop:Stop the active zero-daemon recording, transcribe, deliver text, and exit' \
'toggle:Toggle zero-daemon dictation (stop if recording, start otherwise)' \
'cancel:Cancel the active zero-daemon recording without transcribing or delivering text' \
'status:Print zero-daemon dictation status ("recording" or "idle")' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype dictate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__cancel_commands] )) ||
_voxtype__subcmd__dictate__subcmd__cancel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate cancel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help_commands() {
    local commands; commands=(
'start:Start a zero-daemon recording (loads model while you speak, exits after delivery)' \
'stop:Stop the active zero-daemon recording, transcribe, deliver text, and exit' \
'toggle:Toggle zero-daemon dictation (stop if recording, start otherwise)' \
'cancel:Cancel the active zero-daemon recording without transcribing or delivering text' \
'status:Print zero-daemon dictation status ("recording" or "idle")' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype dictate help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help__subcmd__cancel_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help__subcmd__cancel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate help cancel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help__subcmd__start_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate help start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help__subcmd__stop_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate help stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__help__subcmd__toggle_commands] )) ||
_voxtype__subcmd__dictate__subcmd__help__subcmd__toggle_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate help toggle commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__start_commands] )) ||
_voxtype__subcmd__dictate__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__status_commands] )) ||
_voxtype__subcmd__dictate__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__stop_commands] )) ||
_voxtype__subcmd__dictate__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__dictate__subcmd__toggle_commands] )) ||
_voxtype__subcmd__dictate__subcmd__toggle_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype dictate toggle commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__doctor_commands] )) ||
_voxtype__subcmd__doctor_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype doctor commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help_commands] )) ||
_voxtype__subcmd__help_commands() {
    local commands; commands=(
'daemon:Run as daemon (default if no command specified)' \
'transcribe:Transcribe an audio file or stdin (\`-\`)' \
'dictate:Zero-daemon one-shot dictation (0 MB idle RAM)' \
'transcribe-worker:Internal\: Worker process for GPU-isolated transcription Reads audio from stdin, writes transcription result to stdout' \
'setup:Setup and installation utilities' \
'doctor:Check that everything voxtype needs is installed and working' \
'advise:Inspect effective settings and suggest configuration improvements' \
'config:Show or modify configuration' \
'info:Inspect runtime/install information' \
'keys:Save, remove or check cloud engines'\'' API keys' \
'osd:On-screen display utilities' \
'configure:Open the interactive configuration TUI' \
'settings:Open the graphical settings' \
'status:Show daemon status (for Waybar/polybar integration)' \
'stats:Show dictation stats (words, WPM) parsed from the journal' \
'record:Control recording from external sources (compositor keybindings, scripts)' \
'meeting:Meeting transcription mode' \
'paste-last:Paste your last dictation again, into the focused window' \
'cloud:Voxtype Cloud\: start the free tier, check credentials and usage' \
'history:Recover, search and manage dictation history' \
'learn:Teach \[text.replacements\] from an edited dictation' \
'check-update:Check for updates' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__advise_commands] )) ||
_voxtype__subcmd__help__subcmd__advise_commands() {
    local commands; commands=(
'review:Preview the exact config changes a suggestion would make without writing' \
'apply:Apply a suggestion to config.toml (preserves comments and saves undo state)' \
'dismiss:Dismiss or snooze a suggestion until its snooze expires or evidence changes' \
'undo:Restore the previous configuration from the last applied suggestion' \
'benchmark:Run an optional local benchmark for resident vs subprocess isolation' \
    )
    _describe -t commands 'voxtype help advise commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__advise__subcmd__apply_commands] )) ||
_voxtype__subcmd__help__subcmd__advise__subcmd__apply_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help advise apply commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__advise__subcmd__benchmark_commands] )) ||
_voxtype__subcmd__help__subcmd__advise__subcmd__benchmark_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help advise benchmark commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__advise__subcmd__dismiss_commands] )) ||
_voxtype__subcmd__help__subcmd__advise__subcmd__dismiss_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help advise dismiss commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__advise__subcmd__review_commands] )) ||
_voxtype__subcmd__help__subcmd__advise__subcmd__review_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help advise review commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__advise__subcmd__undo_commands] )) ||
_voxtype__subcmd__help__subcmd__advise__subcmd__undo_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help advise undo commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__check-update_commands] )) ||
_voxtype__subcmd__help__subcmd__check-update_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help check-update commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__cloud_commands] )) ||
_voxtype__subcmd__help__subcmd__cloud_commands() {
    local commands; commands=(
'trial:Start Voxtype Cloud'\''s free tier on this computer' \
'status:Show the license key'\''s source, the token and the device ID' \
'device-id:Print this computer'\''s device ID and what it is made from' \
'plans:Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)' \
    )
    _describe -t commands 'voxtype help cloud commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__cloud__subcmd__device-id_commands] )) ||
_voxtype__subcmd__help__subcmd__cloud__subcmd__device-id_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help cloud device-id commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__cloud__subcmd__plans_commands] )) ||
_voxtype__subcmd__help__subcmd__cloud__subcmd__plans_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help cloud plans commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__cloud__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__cloud__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help cloud status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__cloud__subcmd__trial_commands] )) ||
_voxtype__subcmd__help__subcmd__cloud__subcmd__trial_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help cloud trial commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config_commands] )) ||
_voxtype__subcmd__help__subcmd__config_commands() {
    local commands; commands=(
'select-model:Switch to an installed model and its engine in one write, without downloading or restarting' \
'validate-selection:Check the active engine/model/backend and acceleration backend without loading audio' \
'set:Set a single configuration value in the on-disk config file' \
'unset:Remove a configuration value, restoring its built-in default' \
'rename-profile:Rename a profile, keeping its settings and the profile modifier keys that name it' \
'get:Print resolved configuration values' \
'schema:Describe every settable configuration key' \
    )
    _describe -t commands 'voxtype help config commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__get_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__get_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config get commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__rename-profile_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__rename-profile_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config rename-profile commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__schema_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__schema_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config schema commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__select-model_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__select-model_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config select-model commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__set_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__set_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config set commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__unset_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__unset_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config unset commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__config__subcmd__validate-selection_commands] )) ||
_voxtype__subcmd__help__subcmd__config__subcmd__validate-selection_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help config validate-selection commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__configure_commands] )) ||
_voxtype__subcmd__help__subcmd__configure_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help configure commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__daemon_commands] )) ||
_voxtype__subcmd__help__subcmd__daemon_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help daemon commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__dictate_commands] )) ||
_voxtype__subcmd__help__subcmd__dictate_commands() {
    local commands; commands=(
'start:Start a zero-daemon recording (loads model while you speak, exits after delivery)' \
'stop:Stop the active zero-daemon recording, transcribe, deliver text, and exit' \
'toggle:Toggle zero-daemon dictation (stop if recording, start otherwise)' \
'cancel:Cancel the active zero-daemon recording without transcribing or delivering text' \
'status:Print zero-daemon dictation status ("recording" or "idle")' \
    )
    _describe -t commands 'voxtype help dictate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__dictate__subcmd__cancel_commands] )) ||
_voxtype__subcmd__help__subcmd__dictate__subcmd__cancel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help dictate cancel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__dictate__subcmd__start_commands] )) ||
_voxtype__subcmd__help__subcmd__dictate__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help dictate start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__dictate__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__dictate__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help dictate status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__dictate__subcmd__stop_commands] )) ||
_voxtype__subcmd__help__subcmd__dictate__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help dictate stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__dictate__subcmd__toggle_commands] )) ||
_voxtype__subcmd__help__subcmd__dictate__subcmd__toggle_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help dictate toggle commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__doctor_commands] )) ||
_voxtype__subcmd__help__subcmd__doctor_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help doctor commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history_commands] )) ||
_voxtype__subcmd__help__subcmd__history_commands() {
    local commands; commands=(
'view:Open the history window, or a terminal reader when no window is installed' \
'list:List recent dictations, newest first (the default)' \
'search:Search dictations and meetings by their words' \
'show:Show one dictation in full, with its automatic edits' \
'copy:Copy a dictation'\''s text to the clipboard (the most recent when no ID)' \
'paste:Send a dictation'\''s text again through the normal output path' \
'correct:Set your own correction of a dictation' \
'delete:Delete one dictation from history and the search index' \
'clear:Delete whole days of history' \
'pause:Stop recording dictations until \`voxtype history resume\`' \
'resume:Start recording dictations again after \`voxtype history pause\`' \
'enable:Turn history on (sets history.enabled = true)' \
'disable:Turn history off (sets history.enabled = false); keeps what is stored' \
'rule:Always type a misheard word or phrase your way (adds a text replacement)' \
'retention:Set how many days of history to keep (sets history.retention_days)' \
'status:Whether history is on, paused, and how much it holds' \
'reindex:Rebuild the search index from the day files' \
    )
    _describe -t commands 'voxtype help history commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__clear_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__copy_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__copy_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history copy commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__correct_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__correct_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history correct commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__delete_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__delete_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history delete commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__disable_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__disable_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history disable commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__enable_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__enable_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history enable commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__list_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__list_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history list commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__paste_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__paste_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history paste commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__pause_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__pause_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history pause commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__reindex_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__reindex_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history reindex commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__resume_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__resume_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history resume commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__retention_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__retention_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history retention commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__rule_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__rule_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history rule commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__search_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__search_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history search commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__show_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__show_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history show commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__history__subcmd__view_commands] )) ||
_voxtype__subcmd__help__subcmd__history__subcmd__view_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help history view commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info_commands] )) ||
_voxtype__subcmd__help__subcmd__info_commands() {
    local commands; commands=(
'variants:\[Deprecated in 2.0\] Show single-binary status (2.0 removed 1.x multi-binary variants)' \
'devices:List audio capture devices' \
'models:List downloadable models per engine and which are installed' \
'accel:Report whether the running daemon is GPU-accelerated' \
'engines:List transcription engines and which are compiled into this binary' \
'presets:List the hosted provider presets for Whisper remote mode' \
'recommend:Recommend the best local model for a language on this machine'\''s hardware' \
'styles:List installed OSD styles (Quickshell frontend)' \
    )
    _describe -t commands 'voxtype help info commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__accel_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__accel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info accel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__devices_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__devices_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info devices commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__engines_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__engines_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info engines commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__models_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__models_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info models commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__presets_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__presets_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info presets commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__recommend_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__recommend_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info recommend commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__styles_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__styles_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info styles commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__info__subcmd__variants_commands] )) ||
_voxtype__subcmd__help__subcmd__info__subcmd__variants_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help info variants commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__keys_commands] )) ||
_voxtype__subcmd__help__subcmd__keys_commands() {
    local commands; commands=(
'set:Save a cloud engine'\''s API key, read from standard input' \
'remove:Remove the key file \`keys set\` wrote for an engine or preset' \
'check:Test a provider or preset'\''s API key with a short silent clip' \
'status:Show where each cloud engine'\''s API key comes from, never the key' \
    )
    _describe -t commands 'voxtype help keys commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__keys__subcmd__check_commands] )) ||
_voxtype__subcmd__help__subcmd__keys__subcmd__check_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help keys check commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__keys__subcmd__remove_commands] )) ||
_voxtype__subcmd__help__subcmd__keys__subcmd__remove_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help keys remove commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__keys__subcmd__set_commands] )) ||
_voxtype__subcmd__help__subcmd__keys__subcmd__set_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help keys set commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__keys__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__keys__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help keys status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__learn_commands] )) ||
_voxtype__subcmd__help__subcmd__learn_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help learn commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting_commands() {
    local commands; commands=(
'start:Start a new meeting transcription' \
'stop:Stop the current meeting' \
'pause:Pause the current meeting' \
'resume:Resume a paused meeting' \
'status:Show meeting status' \
'list:List past meetings' \
'export:Export a meeting transcript' \
'share:Share a meeting'\''s summary and notes, and optionally its transcript' \
'actions:List a meeting'\''s action items, or send them to Todoist or as Omarchy reminders' \
'show:Show meeting details' \
'delete:Delete a meeting' \
'recover:Finish or discard meetings the daemon never finished' \
'calendar:Meeting titles from your calendar\: the private iCal link' \
'title:Give a meeting a new title' \
'label:Label a speaker in a meeting transcript' \
'suggest:Check for a call and say whether voxtype would offer to record it' \
'reassign:Move one transcript line to another speaker' \
'edit:Correct the text of one transcript line' \
'delete-line:Hide one transcript line, or bring it back' \
'announcement:Show the recording announcement'\''s voice, or download the Jessica voice' \
'notice:Show the recording-consent notice, or acknowledge it' \
'notes:Read or write a meeting'\''s notes' \
'annotate:Attach a note or highlight to one transcript line' \
'play:Play a meeting'\''s kept audio from a line or a time' \
'search:Search across meetings' \
'my-name:Show the name meetings use for you, or a suggestion for it' \
'waveform:Peak levels of a meeting'\''s kept audio, for drawing a waveform' \
'view:Open the live meeting view' \
'import:Import a recording made elsewhere as a meeting' \
'retranscribe:Transcribe a meeting again from its kept audio' \
'summarize:Generate an AI summary of a meeting' \
'ask:Ask a question about a meeting, during or after it' \
'watch:Watch the meeting in the terminal' \
'soundcheck:Check the meeting microphone and loopback levels without recording' \
'speaker-host:Native messaging host for the voxtype browser extension (started by the browser, not by hand)' \
'assistant:Choose and allow the agent that answers questions and writes summaries' \
'todoist:Connect a Todoist account for \`meeting actions --send todoist\`' \
    )
    _describe -t commands 'voxtype help meeting commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__actions_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__actions_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting actions commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__annotate_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__annotate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting annotate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__announcement_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__announcement_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting announcement commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__ask_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__ask_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting ask commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant_commands() {
    local commands; commands=(
'allow:Allow meeting transcripts to go to an agent' \
'revoke:Stop sending meeting transcripts to an agent' \
'status:Show which agent answers, what was found, and consent per agent' \
    )
    _describe -t commands 'voxtype help meeting assistant commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__allow_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__allow_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting assistant allow commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__revoke_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__revoke_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting assistant revoke commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__assistant__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting assistant status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar_commands() {
    local commands; commands=(
'set-ics:Set your calendar'\''s private iCal link' \
'clear:Forget the iCal link and the events fetched from it' \
'status:Show where meeting titles come from, and the next event' \
    )
    _describe -t commands 'voxtype help meeting calendar commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__clear_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting calendar clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__set-ics_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__set-ics_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting calendar set-ics commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__calendar__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting calendar status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__delete_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__delete_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting delete commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__delete-line_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__delete-line_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting delete-line commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__edit_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__edit_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting edit commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__export_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__export_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting export commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__import_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__import_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting import commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__label_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__label_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting label commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__list_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__list_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting list commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__my-name_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__my-name_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting my-name commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__notes_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__notes_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting notes commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__notice_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__notice_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting notice commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__pause_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__pause_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting pause commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__play_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__play_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting play commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__reassign_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__reassign_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting reassign commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__recover_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__recover_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting recover commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__resume_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__resume_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting resume commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__retranscribe_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__retranscribe_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting retranscribe commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__search_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__search_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting search commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__share_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__share_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting share commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__show_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__show_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting show commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__soundcheck_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__soundcheck_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting soundcheck commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__speaker-host_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__speaker-host_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting speaker-host commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__start_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__stop_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__suggest_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__suggest_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting suggest commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__summarize_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__summarize_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting summarize commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__title_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__title_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting title commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist_commands() {
    local commands; commands=(
'connect:Connect your Todoist account in the browser' \
'disconnect:Forget the Todoist connection on this machine' \
'status:Show whether Todoist is connected' \
    )
    _describe -t commands 'voxtype help meeting todoist commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__connect_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__connect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting todoist connect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__disconnect_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__disconnect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting todoist disconnect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__todoist__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting todoist status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__view_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__view_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting view commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__watch_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__watch_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting watch commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__meeting__subcmd__waveform_commands] )) ||
_voxtype__subcmd__help__subcmd__meeting__subcmd__waveform_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help meeting waveform commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__osd_commands] )) ||
_voxtype__subcmd__help__subcmd__osd_commands() {
    local commands; commands=(
'preview:Show a sample of the on-screen display without recording' \
    )
    _describe -t commands 'voxtype help osd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__osd__subcmd__preview_commands] )) ||
_voxtype__subcmd__help__subcmd__osd__subcmd__preview_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help osd preview commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__paste-last_commands] )) ||
_voxtype__subcmd__help__subcmd__paste-last_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help paste-last commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__record_commands] )) ||
_voxtype__subcmd__help__subcmd__record_commands() {
    local commands; commands=(
'start:Start recording (send SIGUSR1 to daemon)' \
'stop:Stop recording and transcribe (send SIGUSR2 to daemon)' \
'toggle:Toggle recording state' \
'cancel:Cancel current recording or transcription (discard without output)' \
    )
    _describe -t commands 'voxtype help record commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__record__subcmd__cancel_commands] )) ||
_voxtype__subcmd__help__subcmd__record__subcmd__cancel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help record cancel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__record__subcmd__start_commands] )) ||
_voxtype__subcmd__help__subcmd__record__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help record start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__record__subcmd__stop_commands] )) ||
_voxtype__subcmd__help__subcmd__record__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help record stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__record__subcmd__toggle_commands] )) ||
_voxtype__subcmd__help__subcmd__record__subcmd__toggle_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help record toggle commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__settings_commands] )) ||
_voxtype__subcmd__help__subcmd__settings_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help settings commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup_commands] )) ||
_voxtype__subcmd__help__subcmd__setup_commands() {
    local commands; commands=(
'check:Check system configuration and dependencies (same report as \`voxtype doctor\`)' \
'systemd:Install voxtype as a systemd user service (Linux)' \
'icons:Install bundled Linux tray theme icons (embedded pixmaps work without this)' \
'waybar:Show Waybar configuration snippets' \
'dms:DankMaterialShell (DMS) integration' \
'omarchy:Link the packaged Voxtype panel into Omarchy' \
'model:Interactive model selection and download' \
'gpu:Manage GPU acceleration (unified Vulkan backend for Whisper, Parakeet, Cohere, and GGUF)' \
'remote:Use a hosted speech-to-text provider with your own API key' \
'npu:Manage Intel NPU acceleration through OpenVINO' \
'variant:\[Deprecated in 2.0\] Single binary; check or clean up leftover 1.x variants' \
'onnx:\[Deprecated in 2.0\] Legacy alias; 2.0 is a single binary without ONNX Runtime' \
'parakeet:\[Deprecated in 2.0\] Hidden alias for '\''onnx'\'' (backwards compatibility)' \
'compositor:Compositor integration (fixes modifier key interference)' \
'first-run:Choose how to transcribe on a machine with no model\: download one or use the cloud' \
'calibrate:Compare local models using your voice and microphone' \
'migrate:Migrate 1.x models, profiles, and leftover multi-binary artifacts to 2.0' \
'skill:Install the voxtype-setup skill for your coding agents' \
'browser-extension:Connect the voxtype browser extension, which names meeting speakers' \
'vad:Download the Silero VAD model for speech detection' \
'lard:Download, install or inspect the optional English LARD disfluency model' \
'punctuation:Download the optional punctuation/casing model' \
'osd:Apply or list OSD recipe presets, or show which OSD frontend runs' \
'quickshell:Install the Quickshell QML tree for the voxtype-osd-quickshell launcher' \
    )
    _describe -t commands 'voxtype help setup commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__browser-extension_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__browser-extension_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup browser-extension commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__calibrate_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__calibrate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup calibrate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__check_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__check_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup check commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__compositor_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__compositor_commands() {
    local commands; commands=(
'hyprland:Hyprland compositor configuration' \
'sway:Sway compositor configuration' \
'river:River compositor configuration' \
    )
    _describe -t commands 'voxtype help setup compositor commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__hyprland_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__hyprland_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup compositor hyprland commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__river_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__river_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup compositor river commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__sway_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__compositor__subcmd__sway_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup compositor sway commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__dms_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__dms_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup dms commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__first-run_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__first-run_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup first-run commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__gpu_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__gpu_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup gpu commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__icons_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__icons_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup icons commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__lard_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__lard_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup lard commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__migrate_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__migrate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup migrate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__model_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__model_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup model commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__npu_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__npu_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup npu commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__omarchy_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__omarchy_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup omarchy commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__onnx_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__onnx_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup onnx commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__osd_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__osd_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup osd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__parakeet_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__parakeet_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup parakeet commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__punctuation_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__punctuation_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup punctuation commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__quickshell_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__quickshell_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup quickshell commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__remote_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__remote_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup remote commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__skill_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__skill_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup skill commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__systemd_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__systemd_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup systemd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__vad_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__vad_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup vad commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__variant_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__variant_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup variant commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__setup__subcmd__waybar_commands] )) ||
_voxtype__subcmd__help__subcmd__setup__subcmd__waybar_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help setup waybar commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__stats_commands] )) ||
_voxtype__subcmd__help__subcmd__stats_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help stats commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__transcribe_commands] )) ||
_voxtype__subcmd__help__subcmd__transcribe_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help transcribe commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__help__subcmd__transcribe-worker_commands] )) ||
_voxtype__subcmd__help__subcmd__transcribe-worker_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype help transcribe-worker commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history_commands] )) ||
_voxtype__subcmd__history_commands() {
    local commands; commands=(
'view:Open the history window, or a terminal reader when no window is installed' \
'list:List recent dictations, newest first (the default)' \
'search:Search dictations and meetings by their words' \
'show:Show one dictation in full, with its automatic edits' \
'copy:Copy a dictation'\''s text to the clipboard (the most recent when no ID)' \
'paste:Send a dictation'\''s text again through the normal output path' \
'correct:Set your own correction of a dictation' \
'delete:Delete one dictation from history and the search index' \
'clear:Delete whole days of history' \
'pause:Stop recording dictations until \`voxtype history resume\`' \
'resume:Start recording dictations again after \`voxtype history pause\`' \
'enable:Turn history on (sets history.enabled = true)' \
'disable:Turn history off (sets history.enabled = false); keeps what is stored' \
'rule:Always type a misheard word or phrase your way (adds a text replacement)' \
'retention:Set how many days of history to keep (sets history.retention_days)' \
'status:Whether history is on, paused, and how much it holds' \
'reindex:Rebuild the search index from the day files' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype history commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__clear_commands] )) ||
_voxtype__subcmd__history__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__copy_commands] )) ||
_voxtype__subcmd__history__subcmd__copy_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history copy commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__correct_commands] )) ||
_voxtype__subcmd__history__subcmd__correct_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history correct commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__delete_commands] )) ||
_voxtype__subcmd__history__subcmd__delete_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history delete commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__disable_commands] )) ||
_voxtype__subcmd__history__subcmd__disable_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history disable commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__enable_commands] )) ||
_voxtype__subcmd__history__subcmd__enable_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history enable commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help_commands] )) ||
_voxtype__subcmd__history__subcmd__help_commands() {
    local commands; commands=(
'view:Open the history window, or a terminal reader when no window is installed' \
'list:List recent dictations, newest first (the default)' \
'search:Search dictations and meetings by their words' \
'show:Show one dictation in full, with its automatic edits' \
'copy:Copy a dictation'\''s text to the clipboard (the most recent when no ID)' \
'paste:Send a dictation'\''s text again through the normal output path' \
'correct:Set your own correction of a dictation' \
'delete:Delete one dictation from history and the search index' \
'clear:Delete whole days of history' \
'pause:Stop recording dictations until \`voxtype history resume\`' \
'resume:Start recording dictations again after \`voxtype history pause\`' \
'enable:Turn history on (sets history.enabled = true)' \
'disable:Turn history off (sets history.enabled = false); keeps what is stored' \
'rule:Always type a misheard word or phrase your way (adds a text replacement)' \
'retention:Set how many days of history to keep (sets history.retention_days)' \
'status:Whether history is on, paused, and how much it holds' \
'reindex:Rebuild the search index from the day files' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype history help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__clear_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__copy_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__copy_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help copy commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__correct_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__correct_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help correct commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__delete_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__delete_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help delete commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__disable_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__disable_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help disable commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__enable_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__enable_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help enable commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__list_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__list_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help list commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__paste_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__paste_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help paste commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__pause_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__pause_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help pause commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__reindex_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__reindex_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help reindex commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__resume_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__resume_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help resume commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__retention_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__retention_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help retention commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__rule_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__rule_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help rule commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__search_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__search_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help search commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__show_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__show_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help show commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__help__subcmd__view_commands] )) ||
_voxtype__subcmd__history__subcmd__help__subcmd__view_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history help view commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__list_commands] )) ||
_voxtype__subcmd__history__subcmd__list_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history list commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__paste_commands] )) ||
_voxtype__subcmd__history__subcmd__paste_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history paste commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__pause_commands] )) ||
_voxtype__subcmd__history__subcmd__pause_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history pause commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__reindex_commands] )) ||
_voxtype__subcmd__history__subcmd__reindex_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history reindex commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__resume_commands] )) ||
_voxtype__subcmd__history__subcmd__resume_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history resume commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__retention_commands] )) ||
_voxtype__subcmd__history__subcmd__retention_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history retention commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__rule_commands] )) ||
_voxtype__subcmd__history__subcmd__rule_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history rule commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__search_commands] )) ||
_voxtype__subcmd__history__subcmd__search_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history search commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__show_commands] )) ||
_voxtype__subcmd__history__subcmd__show_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history show commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__status_commands] )) ||
_voxtype__subcmd__history__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__history__subcmd__view_commands] )) ||
_voxtype__subcmd__history__subcmd__view_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype history view commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info_commands] )) ||
_voxtype__subcmd__info_commands() {
    local commands; commands=(
'variants:\[Deprecated in 2.0\] Show single-binary status (2.0 removed 1.x multi-binary variants)' \
'devices:List audio capture devices' \
'models:List downloadable models per engine and which are installed' \
'accel:Report whether the running daemon is GPU-accelerated' \
'engines:List transcription engines and which are compiled into this binary' \
'presets:List the hosted provider presets for Whisper remote mode' \
'recommend:Recommend the best local model for a language on this machine'\''s hardware' \
'styles:List installed OSD styles (Quickshell frontend)' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype info commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__accel_commands] )) ||
_voxtype__subcmd__info__subcmd__accel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info accel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__devices_commands] )) ||
_voxtype__subcmd__info__subcmd__devices_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info devices commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__engines_commands] )) ||
_voxtype__subcmd__info__subcmd__engines_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info engines commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help_commands] )) ||
_voxtype__subcmd__info__subcmd__help_commands() {
    local commands; commands=(
'variants:\[Deprecated in 2.0\] Show single-binary status (2.0 removed 1.x multi-binary variants)' \
'devices:List audio capture devices' \
'models:List downloadable models per engine and which are installed' \
'accel:Report whether the running daemon is GPU-accelerated' \
'engines:List transcription engines and which are compiled into this binary' \
'presets:List the hosted provider presets for Whisper remote mode' \
'recommend:Recommend the best local model for a language on this machine'\''s hardware' \
'styles:List installed OSD styles (Quickshell frontend)' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype info help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__accel_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__accel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help accel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__devices_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__devices_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help devices commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__engines_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__engines_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help engines commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__models_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__models_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help models commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__presets_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__presets_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help presets commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__recommend_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__recommend_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help recommend commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__styles_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__styles_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help styles commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__help__subcmd__variants_commands] )) ||
_voxtype__subcmd__info__subcmd__help__subcmd__variants_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info help variants commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__models_commands] )) ||
_voxtype__subcmd__info__subcmd__models_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info models commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__presets_commands] )) ||
_voxtype__subcmd__info__subcmd__presets_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info presets commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__recommend_commands] )) ||
_voxtype__subcmd__info__subcmd__recommend_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info recommend commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__styles_commands] )) ||
_voxtype__subcmd__info__subcmd__styles_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info styles commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__info__subcmd__variants_commands] )) ||
_voxtype__subcmd__info__subcmd__variants_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype info variants commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys_commands] )) ||
_voxtype__subcmd__keys_commands() {
    local commands; commands=(
'set:Save a cloud engine'\''s API key, read from standard input' \
'remove:Remove the key file \`keys set\` wrote for an engine or preset' \
'check:Test a provider or preset'\''s API key with a short silent clip' \
'status:Show where each cloud engine'\''s API key comes from, never the key' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype keys commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__check_commands] )) ||
_voxtype__subcmd__keys__subcmd__check_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys check commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__help_commands] )) ||
_voxtype__subcmd__keys__subcmd__help_commands() {
    local commands; commands=(
'set:Save a cloud engine'\''s API key, read from standard input' \
'remove:Remove the key file \`keys set\` wrote for an engine or preset' \
'check:Test a provider or preset'\''s API key with a short silent clip' \
'status:Show where each cloud engine'\''s API key comes from, never the key' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype keys help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__help__subcmd__check_commands] )) ||
_voxtype__subcmd__keys__subcmd__help__subcmd__check_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys help check commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__keys__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__help__subcmd__remove_commands] )) ||
_voxtype__subcmd__keys__subcmd__help__subcmd__remove_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys help remove commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__help__subcmd__set_commands] )) ||
_voxtype__subcmd__keys__subcmd__help__subcmd__set_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys help set commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__keys__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__remove_commands] )) ||
_voxtype__subcmd__keys__subcmd__remove_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys remove commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__set_commands] )) ||
_voxtype__subcmd__keys__subcmd__set_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys set commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__keys__subcmd__status_commands] )) ||
_voxtype__subcmd__keys__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype keys status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__learn_commands] )) ||
_voxtype__subcmd__learn_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype learn commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting_commands] )) ||
_voxtype__subcmd__meeting_commands() {
    local commands; commands=(
'start:Start a new meeting transcription' \
'stop:Stop the current meeting' \
'pause:Pause the current meeting' \
'resume:Resume a paused meeting' \
'status:Show meeting status' \
'list:List past meetings' \
'export:Export a meeting transcript' \
'share:Share a meeting'\''s summary and notes, and optionally its transcript' \
'actions:List a meeting'\''s action items, or send them to Todoist or as Omarchy reminders' \
'show:Show meeting details' \
'delete:Delete a meeting' \
'recover:Finish or discard meetings the daemon never finished' \
'calendar:Meeting titles from your calendar\: the private iCal link' \
'title:Give a meeting a new title' \
'label:Label a speaker in a meeting transcript' \
'suggest:Check for a call and say whether voxtype would offer to record it' \
'reassign:Move one transcript line to another speaker' \
'edit:Correct the text of one transcript line' \
'delete-line:Hide one transcript line, or bring it back' \
'announcement:Show the recording announcement'\''s voice, or download the Jessica voice' \
'notice:Show the recording-consent notice, or acknowledge it' \
'notes:Read or write a meeting'\''s notes' \
'annotate:Attach a note or highlight to one transcript line' \
'play:Play a meeting'\''s kept audio from a line or a time' \
'search:Search across meetings' \
'my-name:Show the name meetings use for you, or a suggestion for it' \
'waveform:Peak levels of a meeting'\''s kept audio, for drawing a waveform' \
'view:Open the live meeting view' \
'import:Import a recording made elsewhere as a meeting' \
'retranscribe:Transcribe a meeting again from its kept audio' \
'summarize:Generate an AI summary of a meeting' \
'ask:Ask a question about a meeting, during or after it' \
'watch:Watch the meeting in the terminal' \
'soundcheck:Check the meeting microphone and loopback levels without recording' \
'speaker-host:Native messaging host for the voxtype browser extension (started by the browser, not by hand)' \
'assistant:Choose and allow the agent that answers questions and writes summaries' \
'todoist:Connect a Todoist account for \`meeting actions --send todoist\`' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__actions_commands] )) ||
_voxtype__subcmd__meeting__subcmd__actions_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting actions commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__annotate_commands] )) ||
_voxtype__subcmd__meeting__subcmd__annotate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting annotate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__announcement_commands] )) ||
_voxtype__subcmd__meeting__subcmd__announcement_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting announcement commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__ask_commands] )) ||
_voxtype__subcmd__meeting__subcmd__ask_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting ask commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant_commands() {
    local commands; commands=(
'allow:Allow meeting transcripts to go to an agent' \
'revoke:Stop sending meeting transcripts to an agent' \
'status:Show which agent answers, what was found, and consent per agent' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting assistant commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__allow_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__allow_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant allow commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help_commands() {
    local commands; commands=(
'allow:Allow meeting transcripts to go to an agent' \
'revoke:Stop sending meeting transcripts to an agent' \
'status:Show which agent answers, what was found, and consent per agent' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting assistant help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__allow_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__allow_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant help allow commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__revoke_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__revoke_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant help revoke commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__revoke_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__revoke_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant revoke commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__assistant__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__assistant__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting assistant status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar_commands() {
    local commands; commands=(
'set-ics:Set your calendar'\''s private iCal link' \
'clear:Forget the iCal link and the events fetched from it' \
'status:Show where meeting titles come from, and the next event' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting calendar commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__clear_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help_commands() {
    local commands; commands=(
'set-ics:Set your calendar'\''s private iCal link' \
'clear:Forget the iCal link and the events fetched from it' \
'status:Show where meeting titles come from, and the next event' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting calendar help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__clear_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar help clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__set-ics_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__set-ics_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar help set-ics commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__set-ics_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__set-ics_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar set-ics commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__calendar__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__calendar__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting calendar status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__delete_commands] )) ||
_voxtype__subcmd__meeting__subcmd__delete_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting delete commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__delete-line_commands] )) ||
_voxtype__subcmd__meeting__subcmd__delete-line_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting delete-line commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__edit_commands] )) ||
_voxtype__subcmd__meeting__subcmd__edit_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting edit commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__export_commands] )) ||
_voxtype__subcmd__meeting__subcmd__export_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting export commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help_commands() {
    local commands; commands=(
'start:Start a new meeting transcription' \
'stop:Stop the current meeting' \
'pause:Pause the current meeting' \
'resume:Resume a paused meeting' \
'status:Show meeting status' \
'list:List past meetings' \
'export:Export a meeting transcript' \
'share:Share a meeting'\''s summary and notes, and optionally its transcript' \
'actions:List a meeting'\''s action items, or send them to Todoist or as Omarchy reminders' \
'show:Show meeting details' \
'delete:Delete a meeting' \
'recover:Finish or discard meetings the daemon never finished' \
'calendar:Meeting titles from your calendar\: the private iCal link' \
'title:Give a meeting a new title' \
'label:Label a speaker in a meeting transcript' \
'suggest:Check for a call and say whether voxtype would offer to record it' \
'reassign:Move one transcript line to another speaker' \
'edit:Correct the text of one transcript line' \
'delete-line:Hide one transcript line, or bring it back' \
'announcement:Show the recording announcement'\''s voice, or download the Jessica voice' \
'notice:Show the recording-consent notice, or acknowledge it' \
'notes:Read or write a meeting'\''s notes' \
'annotate:Attach a note or highlight to one transcript line' \
'play:Play a meeting'\''s kept audio from a line or a time' \
'search:Search across meetings' \
'my-name:Show the name meetings use for you, or a suggestion for it' \
'waveform:Peak levels of a meeting'\''s kept audio, for drawing a waveform' \
'view:Open the live meeting view' \
'import:Import a recording made elsewhere as a meeting' \
'retranscribe:Transcribe a meeting again from its kept audio' \
'summarize:Generate an AI summary of a meeting' \
'ask:Ask a question about a meeting, during or after it' \
'watch:Watch the meeting in the terminal' \
'soundcheck:Check the meeting microphone and loopback levels without recording' \
'speaker-host:Native messaging host for the voxtype browser extension (started by the browser, not by hand)' \
'assistant:Choose and allow the agent that answers questions and writes summaries' \
'todoist:Connect a Todoist account for \`meeting actions --send todoist\`' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__actions_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__actions_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help actions commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__annotate_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__annotate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help annotate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__announcement_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__announcement_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help announcement commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__ask_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__ask_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help ask commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant_commands() {
    local commands; commands=(
'allow:Allow meeting transcripts to go to an agent' \
'revoke:Stop sending meeting transcripts to an agent' \
'status:Show which agent answers, what was found, and consent per agent' \
    )
    _describe -t commands 'voxtype meeting help assistant commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__allow_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__allow_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help assistant allow commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__revoke_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__revoke_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help assistant revoke commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__assistant__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help assistant status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar_commands() {
    local commands; commands=(
'set-ics:Set your calendar'\''s private iCal link' \
'clear:Forget the iCal link and the events fetched from it' \
'status:Show where meeting titles come from, and the next event' \
    )
    _describe -t commands 'voxtype meeting help calendar commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__clear_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__clear_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help calendar clear commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__set-ics_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__set-ics_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help calendar set-ics commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__calendar__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help calendar status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__delete_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__delete_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help delete commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__delete-line_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__delete-line_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help delete-line commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__edit_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__edit_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help edit commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__export_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__export_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help export commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__import_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__import_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help import commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__label_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__label_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help label commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__list_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__list_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help list commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__my-name_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__my-name_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help my-name commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__notes_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__notes_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help notes commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__notice_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__notice_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help notice commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__pause_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__pause_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help pause commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__play_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__play_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help play commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__reassign_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__reassign_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help reassign commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__recover_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__recover_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help recover commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__resume_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__resume_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help resume commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__retranscribe_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__retranscribe_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help retranscribe commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__search_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__search_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help search commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__share_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__share_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help share commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__show_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__show_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help show commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__soundcheck_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__soundcheck_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help soundcheck commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__speaker-host_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__speaker-host_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help speaker-host commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__start_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__stop_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__suggest_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__suggest_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help suggest commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__summarize_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__summarize_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help summarize commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__title_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__title_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help title commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist_commands() {
    local commands; commands=(
'connect:Connect your Todoist account in the browser' \
'disconnect:Forget the Todoist connection on this machine' \
'status:Show whether Todoist is connected' \
    )
    _describe -t commands 'voxtype meeting help todoist commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__connect_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__connect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help todoist connect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__disconnect_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__disconnect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help todoist disconnect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__todoist__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help todoist status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__view_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__view_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help view commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__watch_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__watch_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help watch commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__help__subcmd__waveform_commands] )) ||
_voxtype__subcmd__meeting__subcmd__help__subcmd__waveform_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting help waveform commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__import_commands] )) ||
_voxtype__subcmd__meeting__subcmd__import_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting import commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__label_commands] )) ||
_voxtype__subcmd__meeting__subcmd__label_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting label commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__list_commands] )) ||
_voxtype__subcmd__meeting__subcmd__list_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting list commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__my-name_commands] )) ||
_voxtype__subcmd__meeting__subcmd__my-name_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting my-name commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__notes_commands] )) ||
_voxtype__subcmd__meeting__subcmd__notes_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting notes commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__notice_commands] )) ||
_voxtype__subcmd__meeting__subcmd__notice_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting notice commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__pause_commands] )) ||
_voxtype__subcmd__meeting__subcmd__pause_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting pause commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__play_commands] )) ||
_voxtype__subcmd__meeting__subcmd__play_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting play commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__reassign_commands] )) ||
_voxtype__subcmd__meeting__subcmd__reassign_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting reassign commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__recover_commands] )) ||
_voxtype__subcmd__meeting__subcmd__recover_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting recover commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__resume_commands] )) ||
_voxtype__subcmd__meeting__subcmd__resume_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting resume commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__retranscribe_commands] )) ||
_voxtype__subcmd__meeting__subcmd__retranscribe_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting retranscribe commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__search_commands] )) ||
_voxtype__subcmd__meeting__subcmd__search_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting search commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__share_commands] )) ||
_voxtype__subcmd__meeting__subcmd__share_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting share commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__show_commands] )) ||
_voxtype__subcmd__meeting__subcmd__show_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting show commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__soundcheck_commands] )) ||
_voxtype__subcmd__meeting__subcmd__soundcheck_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting soundcheck commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__speaker-host_commands] )) ||
_voxtype__subcmd__meeting__subcmd__speaker-host_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting speaker-host commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__start_commands] )) ||
_voxtype__subcmd__meeting__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__stop_commands] )) ||
_voxtype__subcmd__meeting__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__suggest_commands] )) ||
_voxtype__subcmd__meeting__subcmd__suggest_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting suggest commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__summarize_commands] )) ||
_voxtype__subcmd__meeting__subcmd__summarize_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting summarize commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__title_commands] )) ||
_voxtype__subcmd__meeting__subcmd__title_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting title commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist_commands() {
    local commands; commands=(
'connect:Connect your Todoist account in the browser' \
'disconnect:Forget the Todoist connection on this machine' \
'status:Show whether Todoist is connected' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting todoist commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__connect_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__connect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist connect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__disconnect_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__disconnect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist disconnect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help_commands() {
    local commands; commands=(
'connect:Connect your Todoist account in the browser' \
'disconnect:Forget the Todoist connection on this machine' \
'status:Show whether Todoist is connected' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype meeting todoist help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__connect_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__connect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist help connect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__disconnect_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__disconnect_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist help disconnect commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__help__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist help status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__todoist__subcmd__status_commands] )) ||
_voxtype__subcmd__meeting__subcmd__todoist__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting todoist status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__view_commands] )) ||
_voxtype__subcmd__meeting__subcmd__view_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting view commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__watch_commands] )) ||
_voxtype__subcmd__meeting__subcmd__watch_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting watch commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__meeting__subcmd__waveform_commands] )) ||
_voxtype__subcmd__meeting__subcmd__waveform_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype meeting waveform commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__osd_commands] )) ||
_voxtype__subcmd__osd_commands() {
    local commands; commands=(
'preview:Show a sample of the on-screen display without recording' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype osd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__osd__subcmd__help_commands] )) ||
_voxtype__subcmd__osd__subcmd__help_commands() {
    local commands; commands=(
'preview:Show a sample of the on-screen display without recording' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype osd help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__osd__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__osd__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype osd help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__osd__subcmd__help__subcmd__preview_commands] )) ||
_voxtype__subcmd__osd__subcmd__help__subcmd__preview_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype osd help preview commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__osd__subcmd__preview_commands] )) ||
_voxtype__subcmd__osd__subcmd__preview_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype osd preview commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__paste-last_commands] )) ||
_voxtype__subcmd__paste-last_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype paste-last commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record_commands] )) ||
_voxtype__subcmd__record_commands() {
    local commands; commands=(
'start:Start recording (send SIGUSR1 to daemon)' \
'stop:Stop recording and transcribe (send SIGUSR2 to daemon)' \
'toggle:Toggle recording state' \
'cancel:Cancel current recording or transcription (discard without output)' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype record commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__cancel_commands] )) ||
_voxtype__subcmd__record__subcmd__cancel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record cancel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__help_commands] )) ||
_voxtype__subcmd__record__subcmd__help_commands() {
    local commands; commands=(
'start:Start recording (send SIGUSR1 to daemon)' \
'stop:Stop recording and transcribe (send SIGUSR2 to daemon)' \
'toggle:Toggle recording state' \
'cancel:Cancel current recording or transcription (discard without output)' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype record help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__help__subcmd__cancel_commands] )) ||
_voxtype__subcmd__record__subcmd__help__subcmd__cancel_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record help cancel commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__record__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__help__subcmd__start_commands] )) ||
_voxtype__subcmd__record__subcmd__help__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record help start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__help__subcmd__stop_commands] )) ||
_voxtype__subcmd__record__subcmd__help__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record help stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__help__subcmd__toggle_commands] )) ||
_voxtype__subcmd__record__subcmd__help__subcmd__toggle_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record help toggle commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__start_commands] )) ||
_voxtype__subcmd__record__subcmd__start_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record start commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__stop_commands] )) ||
_voxtype__subcmd__record__subcmd__stop_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record stop commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__record__subcmd__toggle_commands] )) ||
_voxtype__subcmd__record__subcmd__toggle_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype record toggle commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__settings_commands] )) ||
_voxtype__subcmd__settings_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype settings commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup_commands] )) ||
_voxtype__subcmd__setup_commands() {
    local commands; commands=(
'check:Check system configuration and dependencies (same report as \`voxtype doctor\`)' \
'systemd:Install voxtype as a systemd user service (Linux)' \
'icons:Install bundled Linux tray theme icons (embedded pixmaps work without this)' \
'waybar:Show Waybar configuration snippets' \
'dms:DankMaterialShell (DMS) integration' \
'omarchy:Link the packaged Voxtype panel into Omarchy' \
'model:Interactive model selection and download' \
'gpu:Manage GPU acceleration (unified Vulkan backend for Whisper, Parakeet, Cohere, and GGUF)' \
'remote:Use a hosted speech-to-text provider with your own API key' \
'npu:Manage Intel NPU acceleration through OpenVINO' \
'variant:\[Deprecated in 2.0\] Single binary; check or clean up leftover 1.x variants' \
'onnx:\[Deprecated in 2.0\] Legacy alias; 2.0 is a single binary without ONNX Runtime' \
'parakeet:\[Deprecated in 2.0\] Hidden alias for '\''onnx'\'' (backwards compatibility)' \
'compositor:Compositor integration (fixes modifier key interference)' \
'first-run:Choose how to transcribe on a machine with no model\: download one or use the cloud' \
'calibrate:Compare local models using your voice and microphone' \
'migrate:Migrate 1.x models, profiles, and leftover multi-binary artifacts to 2.0' \
'skill:Install the voxtype-setup skill for your coding agents' \
'browser-extension:Connect the voxtype browser extension, which names meeting speakers' \
'vad:Download the Silero VAD model for speech detection' \
'lard:Download, install or inspect the optional English LARD disfluency model' \
'punctuation:Download the optional punctuation/casing model' \
'osd:Apply or list OSD recipe presets, or show which OSD frontend runs' \
'quickshell:Install the Quickshell QML tree for the voxtype-osd-quickshell launcher' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype setup commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__browser-extension_commands] )) ||
_voxtype__subcmd__setup__subcmd__browser-extension_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup browser-extension commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__calibrate_commands] )) ||
_voxtype__subcmd__setup__subcmd__calibrate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup calibrate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__check_commands] )) ||
_voxtype__subcmd__setup__subcmd__check_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup check commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor_commands() {
    local commands; commands=(
'hyprland:Hyprland compositor configuration' \
'sway:Sway compositor configuration' \
'river:River compositor configuration' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype setup compositor commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__help_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__help_commands() {
    local commands; commands=(
'hyprland:Hyprland compositor configuration' \
'sway:Sway compositor configuration' \
'river:River compositor configuration' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype setup compositor help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__hyprland_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__hyprland_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor help hyprland commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__river_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__river_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor help river commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__sway_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__help__subcmd__sway_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor help sway commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__hyprland_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__hyprland_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor hyprland commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__river_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__river_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor river commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__compositor__subcmd__sway_commands] )) ||
_voxtype__subcmd__setup__subcmd__compositor__subcmd__sway_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup compositor sway commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__dms_commands] )) ||
_voxtype__subcmd__setup__subcmd__dms_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup dms commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__first-run_commands] )) ||
_voxtype__subcmd__setup__subcmd__first-run_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup first-run commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__gpu_commands] )) ||
_voxtype__subcmd__setup__subcmd__gpu_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup gpu commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help_commands] )) ||
_voxtype__subcmd__setup__subcmd__help_commands() {
    local commands; commands=(
'check:Check system configuration and dependencies (same report as \`voxtype doctor\`)' \
'systemd:Install voxtype as a systemd user service (Linux)' \
'icons:Install bundled Linux tray theme icons (embedded pixmaps work without this)' \
'waybar:Show Waybar configuration snippets' \
'dms:DankMaterialShell (DMS) integration' \
'omarchy:Link the packaged Voxtype panel into Omarchy' \
'model:Interactive model selection and download' \
'gpu:Manage GPU acceleration (unified Vulkan backend for Whisper, Parakeet, Cohere, and GGUF)' \
'remote:Use a hosted speech-to-text provider with your own API key' \
'npu:Manage Intel NPU acceleration through OpenVINO' \
'variant:\[Deprecated in 2.0\] Single binary; check or clean up leftover 1.x variants' \
'onnx:\[Deprecated in 2.0\] Legacy alias; 2.0 is a single binary without ONNX Runtime' \
'parakeet:\[Deprecated in 2.0\] Hidden alias for '\''onnx'\'' (backwards compatibility)' \
'compositor:Compositor integration (fixes modifier key interference)' \
'first-run:Choose how to transcribe on a machine with no model\: download one or use the cloud' \
'calibrate:Compare local models using your voice and microphone' \
'migrate:Migrate 1.x models, profiles, and leftover multi-binary artifacts to 2.0' \
'skill:Install the voxtype-setup skill for your coding agents' \
'browser-extension:Connect the voxtype browser extension, which names meeting speakers' \
'vad:Download the Silero VAD model for speech detection' \
'lard:Download, install or inspect the optional English LARD disfluency model' \
'punctuation:Download the optional punctuation/casing model' \
'osd:Apply or list OSD recipe presets, or show which OSD frontend runs' \
'quickshell:Install the Quickshell QML tree for the voxtype-osd-quickshell launcher' \
'help:Print this message or the help of the given subcommand(s)' \
    )
    _describe -t commands 'voxtype setup help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__browser-extension_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__browser-extension_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help browser-extension commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__calibrate_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__calibrate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help calibrate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__check_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__check_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help check commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__compositor_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__compositor_commands() {
    local commands; commands=(
'hyprland:Hyprland compositor configuration' \
'sway:Sway compositor configuration' \
'river:River compositor configuration' \
    )
    _describe -t commands 'voxtype setup help compositor commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__hyprland_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__hyprland_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help compositor hyprland commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__river_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__river_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help compositor river commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__sway_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__compositor__subcmd__sway_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help compositor sway commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__dms_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__dms_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help dms commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__first-run_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__first-run_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help first-run commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__gpu_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__gpu_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help gpu commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__help_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__help_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help help commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__icons_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__icons_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help icons commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__lard_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__lard_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help lard commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__migrate_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__migrate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help migrate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__model_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__model_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help model commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__npu_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__npu_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help npu commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__omarchy_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__omarchy_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help omarchy commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__onnx_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__onnx_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help onnx commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__osd_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__osd_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help osd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__parakeet_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__parakeet_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help parakeet commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__punctuation_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__punctuation_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help punctuation commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__quickshell_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__quickshell_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help quickshell commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__remote_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__remote_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help remote commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__skill_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__skill_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help skill commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__systemd_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__systemd_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help systemd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__vad_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__vad_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help vad commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__variant_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__variant_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help variant commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__help__subcmd__waybar_commands] )) ||
_voxtype__subcmd__setup__subcmd__help__subcmd__waybar_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup help waybar commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__icons_commands] )) ||
_voxtype__subcmd__setup__subcmd__icons_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup icons commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__lard_commands] )) ||
_voxtype__subcmd__setup__subcmd__lard_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup lard commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__migrate_commands] )) ||
_voxtype__subcmd__setup__subcmd__migrate_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup migrate commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__model_commands] )) ||
_voxtype__subcmd__setup__subcmd__model_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup model commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__npu_commands] )) ||
_voxtype__subcmd__setup__subcmd__npu_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup npu commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__omarchy_commands] )) ||
_voxtype__subcmd__setup__subcmd__omarchy_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup omarchy commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__onnx_commands] )) ||
_voxtype__subcmd__setup__subcmd__onnx_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup onnx commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__osd_commands] )) ||
_voxtype__subcmd__setup__subcmd__osd_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup osd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__parakeet_commands] )) ||
_voxtype__subcmd__setup__subcmd__parakeet_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup parakeet commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__punctuation_commands] )) ||
_voxtype__subcmd__setup__subcmd__punctuation_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup punctuation commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__quickshell_commands] )) ||
_voxtype__subcmd__setup__subcmd__quickshell_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup quickshell commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__remote_commands] )) ||
_voxtype__subcmd__setup__subcmd__remote_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup remote commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__skill_commands] )) ||
_voxtype__subcmd__setup__subcmd__skill_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup skill commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__systemd_commands] )) ||
_voxtype__subcmd__setup__subcmd__systemd_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup systemd commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__vad_commands] )) ||
_voxtype__subcmd__setup__subcmd__vad_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup vad commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__variant_commands] )) ||
_voxtype__subcmd__setup__subcmd__variant_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup variant commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__setup__subcmd__waybar_commands] )) ||
_voxtype__subcmd__setup__subcmd__waybar_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype setup waybar commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__stats_commands] )) ||
_voxtype__subcmd__stats_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype stats commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__status_commands] )) ||
_voxtype__subcmd__status_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype status commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__transcribe_commands] )) ||
_voxtype__subcmd__transcribe_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype transcribe commands' commands "$@"
}
(( $+functions[_voxtype__subcmd__transcribe-worker_commands] )) ||
_voxtype__subcmd__transcribe-worker_commands() {
    local commands; commands=()
    _describe -t commands 'voxtype transcribe-worker commands' commands "$@"
}

if [ "$funcstack[1]" = "_voxtype" ]; then
    _voxtype "$@"
else
    compdef _voxtype voxtype
fi
