# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_voxtype_global_optspecs
    string join \n c/config= oneshot v/verbose tray= omarchy-link-settings-plugin= q/quiet model= engine= source= local-engine= cloud-engine= local-fallback no-local-fallback fallback-on-empty no-fallback-on-empty streaming-recovery= streaming-stop-timeout-secs= streaming-commit= streaming-preview-file= streaming-final-pass= gguf-model= gguf-architecture= gguf-language= gguf-backend= gguf-streaming language= translate threads= gpu-isolation gpu-device= gpu-required on-demand-loading secondary-model= eager-processing no-whisper-context-optimization initial-prompt= flash-attention whisper-mode= remote-endpoint= remote-provider= remote-path= remote-model= remote-api-key= remote-api-key-file= remote-timeout-secs= remote-send-auto-language= remote-fallback remote-audio-format= remote-opus-bitrate-kbps= soniox-api-key= soniox-region= deepgram-api-key-file= xai-api-key-file= xai-endpoint= xai-format= xai-timeout-secs= assemblyai-api-key-file= assemblyai-cleanup= assemblyai-endpoint= assemblyai-timeout-secs= assemblyai-stt-prompt= assemblyai-llm-instruction= assemblyai-rewrite-mode= elevenlabs-api-key-file= elevenlabs-region= elevenlabs-language= elevenlabs-secondary-languages= elevenlabs-mode= elevenlabs-model= elevenlabs-realtime-model= elevenlabs-commit-strategy= elevenlabs-no-verbatim elevenlabs-verbatim elevenlabs-vad-silence-threshold-secs= voxtype-cloud-allow-custom-endpoint voxtype-cloud-timeout-secs= hotkey= toggle no-hotkey cancel-key= paste-last-key= model-modifier= audio-device= max-duration= audio-feedback no-audio-feedback keep-failed-recordings no-keep-failed-recordings pause-media duck-media duck-media-volume= duck-media-fade-ms= dead-input-check no-dead-input-check dead-input-window= dead-input-threshold= wait-for-device no-wait-for-device clipboard paste restore-clipboard restore-clipboard-delay-ms= driver= auto-submit no-auto-submit fallback-to-clipboard no-fallback-to-clipboard keep-undelivered-text no-keep-undelivered-text paste-keys= paste-keys-terminal= file-path= file-mode= pre-type-delay= wtype-delay= wtype-shift-prefix type-delay= dotool-xkb-layout= dotool-xkb-variant= uinput-xkb-layout= uinput-xkb-variant= uinput-ready-command= eitype-xkb-layout= eitype-xkb-variant= pre-output-command= post-output-command= pre-recording-command= wait-for-modifier-release no-wait-for-modifier-release modifier-release-timeout-ms= lard-disfluency no-lard-disfluency lard-model-path= text-language= punctuation-casing no-punctuation-casing spoken-punctuation no-spoken-punctuation collapse-restarts no-collapse-restarts repair-sentence-breaks no-repair-sentence-breaks format-numbers no-format-numbers shift-enter-newlines no-shift-enter-newlines smart-auto-submit no-smart-auto-submit filter-fillers no-filter-fillers strip-model-punctuation no-strip-model-punctuation append-text= vad vad-threshold= vad-backend= vad-min-speech-ms= post-process-backend= post-process-model= post-process-url= post-process-api-key-file= post-process-prompt= post-process-reasoning-effort= summary-backend= summary-omarchy-model= summary-openai-url= summary-openai-model= summary-openai-api-key-file= history= history-paused= history-retention-days= history-exclude-apps= history-record-app= history-record-window-title= api= api-host= api-port= api-max-upload-mb= api-max-audio-secs= api-max-queued-requests= api-key-file= h/help V/version
end

function __fish_voxtype_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_voxtype_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_voxtype_using_subcommand
    set -l cmd (__fish_voxtype_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c voxtype -n "__fish_voxtype_needs_command" -s c -l config -d 'Path to config file' -r -F
complete -c voxtype -n "__fish_voxtype_needs_command" -l tray -d 'Native Linux tray (enabled by default). Use --tray=false to disable' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l omarchy-link-settings-plugin -d 'On Omarchy, link the packaged Settings panel on daemon start (enabled by default). Use --omarchy-link-settings-plugin=false to opt out' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l model -d 'Override transcription model' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l engine -d 'Override transcription engine' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l source -d 'Dictate with the local or the cloud setup' -r -f -a "local\t''
cloud\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l local-engine -d 'Engine of the local setup' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l cloud-engine -d 'Engine of the cloud setup' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l streaming-recovery -d 'Recover lost streaming dictation with the configured batch backend (enabled by default). Use --streaming-recovery=false to disable' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l streaming-stop-timeout-secs -d 'Maximum seconds (1-120, built-in default 30) to wait for a streaming backend to finish after stop before recovering the dictation' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l streaming-commit -d 'When streamed text is output: live types each segment as you speak (no post-processing); on_stop transcribes live but types nothing until you stop, then processes, post-processes and outputs the whole transcript once (or use VOXTYPE_STREAMING_COMMIT env var)' -r -f -a "live\t''
on_stop\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l streaming-preview-file -d 'Mirror what a streaming session has heard so far to this file, for an OSD or status bar; "auto" is $XDG_RUNTIME_DIR/voxtype/live_text (or use VOXTYPE_STREAMING_PREVIEW_FILE env var)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l streaming-final-pass -d 'With --streaming-commit on_stop: transcribe the whole recording again on stop with the engine\'s batch path, and output that instead of the streamed text (or use VOXTYPE_STREAMING_FINAL_PASS env var). Use --streaming-final-pass=false to output the streamed text' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l gguf-model -d 'GGUF checkpoint path for the shared native engine' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l gguf-architecture -d 'Expected GGUF general.architecture value' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l gguf-language -d 'Language hint for the selected GGUF checkpoint' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l gguf-backend -d 'transcribe.cpp backend: auto, cpu, cpu_accel, vulkan, metal, cuda, or rocm' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l language -d 'Language for the active engine (e.g., en, fr, auto, or for Whisper: en,fr,de)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l threads -d 'Number of CPU threads for inference' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l gpu-device -d 'GPU device index for multi-GPU systems (e.g., 1 for discrete GPU)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l secondary-model -d 'Secondary model for difficult audio (used with --model-modifier)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l initial-prompt -d 'Initial prompt to provide context for transcription' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l whisper-mode -d 'Whisper execution mode: local, remote, or cli' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-endpoint -d 'Remote server endpoint URL (for remote whisper mode)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-provider -d 'Hosted provider preset for remote mode: fills in the endpoint, model and API key variable (e.g. GROQ_API_KEY). Explicit --remote-* flags win' -r -f -a "groq\t''
openai\t''
together\t''
mistral\t''
aiapi_network\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-path -d 'Request path appended to the remote endpoint, for servers that don\'t use the OpenAI paths (e.g. /inference for a stock whisper.cpp server)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-model -d 'Model name to send to remote server' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-api-key -d 'API key for remote server (or use VOXTYPE_WHISPER_API_KEY env var)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-api-key-file -d 'File holding the remote API key, so it stays out of config.toml and shell history' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-timeout-secs -d 'Timeout in seconds for remote transcription requests (default: 30)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-send-auto-language -d 'Send language=auto explicitly when language is "auto" (needed by whisper.cpp\'s server, rejected by OpenAI). Use --remote-send-auto-language=false to override a config or env setting' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-audio-format -d 'Audio format uploaded to a remote server: wav (default) or opus' -r -f -a "wav\t''
opus\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-opus-bitrate-kbps -d 'Ogg Opus bitrate in kbps for remote uploads (default: 32)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l soniox-api-key -d 'API key for Soniox (or use SONIOX_API_KEY env var)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l soniox-region -d 'Soniox data-residency region of your API key\'s project: us, eu, jp, in (or use VOXTYPE_SONIOX_REGION env var)' -r -f -a "us\t''
eu\t''
jp\t''
in\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l deepgram-api-key-file -d 'File holding the Deepgram API key (or use VOXTYPE_DEEPGRAM_API_KEY_FILE). DEEPGRAM_API_KEY or VOXTYPE_DEEPGRAM_API_KEY, when set, take precedence' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l xai-api-key-file -d 'File holding the xAI API key (or use VOXTYPE_XAI_API_KEY_FILE). XAI_API_KEY or VOXTYPE_XAI_API_KEY, when set, take precedence' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l xai-endpoint -d 'xAI speech-to-text endpoint (or use VOXTYPE_XAI_ENDPOINT). Default: https://api.x.ai/v1/stt' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l xai-format -d 'Enable xAI inverse text normalization / formatting (or use VOXTYPE_XAI_FORMAT). Use --xai-format=false to disable' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l xai-timeout-secs -d 'Timeout in seconds for xAI speech-to-text requests (or use VOXTYPE_XAI_TIMEOUT_SECS)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-api-key-file -d 'File holding the AssemblyAI API key (or use VOXTYPE_ASSEMBLYAI_API_KEY_FILE). ASSEMBLYAI_API_KEY or VOXTYPE_ASSEMBLYAI_API_KEY, when set, take precedence' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-cleanup -d 'Type AssemblyAI\'s cleaned-up transcript (true, the default) or the words as spoken (false) (or use VOXTYPE_ASSEMBLYAI_CLEANUP)' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-endpoint -d 'AssemblyAI Dictation API endpoint (or use VOXTYPE_ASSEMBLYAI_ENDPOINT). Default: https://dictation.assemblyai.com/v1/transcribe' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-timeout-secs -d 'Timeout in seconds for AssemblyAI requests (or use VOXTYPE_ASSEMBLYAI_TIMEOUT_SECS)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-stt-prompt -d 'Context for AssemblyAI\'s transcription, such as the topic or how names are spelled, up to 6000 characters (or use VOXTYPE_ASSEMBLYAI_STT_PROMPT)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-llm-instruction -d 'Replace AssemblyAI\'s default cleanup task, e.g. "Rewrite as a bulleted list" (or use VOXTYPE_ASSEMBLYAI_LLM_INSTRUCTION)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l assemblyai-rewrite-mode -d 'How AssemblyAI cleans up the transcript: smart (its default) or fast (or use VOXTYPE_ASSEMBLYAI_REWRITE_MODE)' -r -f -a "smart\t''
fast\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-api-key-file -d 'File holding the ElevenLabs API key (or use VOXTYPE_ELEVENLABS_API_KEY_FILE). ELEVENLABS_API_KEY or VOXTYPE_ELEVENLABS_API_KEY, when set, take precedence' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-region -d 'ElevenLabs API region' -r -f -a "global\t''
us\t''
eu\t''
india\t''
singapore\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-language -d 'Language hint for ElevenLabs (ISO 639-1 or ISO 639-3)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-secondary-languages -d 'Additional language hints for ElevenLabs mixed-language speech (comma-separated, e.g., ru,de)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-mode -d 'ElevenLabs dictation mode: batch, realtime, or partials' -r -f -a "batch\t''
realtime\t''
partials\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-model -d 'ElevenLabs model for batch transcription (e.g., scribe_v3)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-realtime-model -d 'ElevenLabs model for realtime and partials modes (e.g., scribe_v3_live)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-commit-strategy -d 'When ElevenLabs commits realtime segments: vad or manual' -r -f -a "vad\t''
manual\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-vad-silence-threshold-secs -d 'Seconds of silence before ElevenLabs commits a realtime segment' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l voxtype-cloud-timeout-secs -d 'Seconds Voxtype Cloud waits for one request (default 180, or use VOXTYPE_CLOUD_TIMEOUT_SECS)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l hotkey -d 'Override hotkey (e.g., SCROLLLOCK, PAUSE, F13, MEDIA, WEV_234, EVTEST_226)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l cancel-key -d 'Cancel key for aborting recording or transcription (e.g., ESC, BACKSPACE, F12)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l paste-last-key -d 'Key that pastes the last dictation again (e.g., CTRL+ALT+V, F9); needs history on' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l model-modifier -d 'Modifier key for secondary model selection (e.g., LEFTSHIFT)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l audio-device -d 'Audio input device name (or "default" for system default)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l max-duration -d 'Maximum recording duration in seconds (safety limit)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l duck-media-volume -d 'Percent of its current amplitude ducked media keeps (50 = half, -6 dB)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l duck-media-fade-ms -d 'Milliseconds to fade ducked media down and back up (0 = instant)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l dead-input-window -d 'Milliseconds of all-zero microphone input before the recording is stopped' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l dead-input-threshold -d 'Microphone level, in dBFS, that ends the silent-input check early' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l restore-clipboard-delay-ms -d 'Delay in milliseconds after paste before restoring clipboard (default: 200)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l driver -d 'Output driver order (comma-separated)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l paste-keys -d 'Keystroke for paste mode (e.g., ctrl+v, shift+insert, ctrl+shift+v), or "auto" (the default) for ctrl+v in GUI apps and --paste-keys-terminal in terminals' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l paste-keys-terminal -d 'Keystroke for paste mode when the focused window is a terminal (default: ctrl+shift+v; detected on Hyprland, Sway and niri)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l file-path -d 'File path for file output mode' -r -F
complete -c voxtype -n "__fish_voxtype_needs_command" -l file-mode -d 'File write mode: overwrite or append' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l pre-type-delay -d 'Delay before typing starts (ms), helps prevent first character drop' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l wtype-delay -d 'DEPRECATED: Use --pre-type-delay instead' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l type-delay -d 'Delay between typed characters in milliseconds (0 = fastest)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l dotool-xkb-layout -d 'Keyboard layout for dotool (e.g., de, fr)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l dotool-xkb-variant -d 'Keyboard layout variant for dotool (e.g., nodeadkeys)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l uinput-xkb-layout -d 'Layout assigned to the Voxtype virtual keyboard (native uinput driver)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l uinput-xkb-variant -d 'Variant assigned to the Voxtype virtual keyboard (native uinput driver)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l uinput-ready-command -d 'Device readiness hook; receives the compiled native XKB keymap on stdin' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l eitype-xkb-layout -d 'Keyboard layout for eitype (e.g., de, ru, us). Passed as `-l <LAYOUT>`. Overrides any layout derived from the transcribed language' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l eitype-xkb-variant -d 'Keyboard layout variant for eitype (e.g., dvorak, colemak)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l pre-output-command -d 'Command to run before typing output (e.g., compositor submap switch)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-output-command -d 'Command to run after typing output (e.g., reset compositor submap)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l pre-recording-command -d 'Command to run when recording starts (e.g., switch to compositor submap)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l modifier-release-timeout-ms -d 'Maximum milliseconds to wait for modifier release before falling back to clipboard' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l lard-model-path -d 'Local LARD VXDF model file (never downloaded at startup)' -r -F
complete -c voxtype -n "__fish_voxtype_needs_command" -l text-language -d 'Language you dictate in, for text cleanup (e.g. en, en-US, pt-BR, auto)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l append-text -d 'Text to append after each transcription (e.g., " " for trailing space)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l vad-threshold -d 'VAD speech detection threshold (0.0-1.0, default: 0.5). Lower = more sensitive, Higher = less sensitive' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l vad-backend -d 'VAD backend: auto, energy, whisper' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l vad-min-speech-ms -d 'Minimum speech duration in milliseconds for VAD' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-process-backend -d 'Dictation cleanup backend: command, omarchy or openai (models add ~2-6 s per dictation)' -r -f -a "command\t''
omarchy\t''
openai\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-process-model -d 'Model for the post-process model backend (Omarchy recipe or model id)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-process-url -d 'Server URL for the openai post-process backend, including /v1' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-process-api-key-file -d 'File holding the API key for the openai post-process backend' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-process-prompt -d 'Instructions for the post-process model backend (replaces the built-in prompt)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l post-process-reasoning-effort -d 'Reasoning effort for the openai post-process backend (e.g. none, minimal, low)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l summary-backend -d 'Meeting summary backend: disabled, local, remote, omarchy, openai' -r -f -a "disabled\t''
agent\t''
local\t''
remote\t''
omarchy\t''
openai\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l summary-omarchy-model -d 'Omarchy recipe for the omarchy summary backend (default: last started)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l summary-openai-url -d 'Server URL for the openai summary backend, including /v1' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l summary-openai-model -d 'Model id for the openai summary backend' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l summary-openai-api-key-file -d 'File holding the API key for the openai summary backend' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l history -d 'Record dictations to history. Use --history=false to turn it off for this run' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l history-paused -d 'Pause history: nothing dictated is written until resumed' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l history-retention-days -d 'Days of history to keep (0 keeps it forever; default 30)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l history-exclude-apps -d 'Comma-separated apps never recorded to history' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l history-record-app -d 'Record which app each dictation went to (default true)' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l history-record-window-title -d 'Also record the focused window\'s title (default false)' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l api -d 'Serve the OpenAI-compatible speech-to-text API from the daemon. Use --api=false to turn it off for this run' -r -f -a "true\t''
false\t''"
complete -c voxtype -n "__fish_voxtype_needs_command" -l api-host -d 'Address the local API listens on (default 127.0.0.1)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l api-port -d 'TCP port the local API listens on (default 8573)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l api-max-upload-mb -d 'Largest upload the local API accepts, in MB (default 25)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l api-max-audio-secs -d 'Longest audio the local API transcribes, in seconds (default 600)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l api-max-queued-requests -d 'Local API requests that may wait for a busy model (default 4)' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l api-key-file -d 'File holding the bearer key local API clients must send' -r
complete -c voxtype -n "__fish_voxtype_needs_command" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_needs_command" -s v -l verbose -d 'Increase verbosity (-v = debug, -vv = trace). Dictated text is only logged from debug up'
complete -c voxtype -n "__fish_voxtype_needs_command" -s q -l quiet -d 'Quiet mode (errors only)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l local-fallback -d 'Fall back to [dictation] local_engine on transient cloud failures'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-local-fallback -d 'Disable cloud-to-local fallback (overrides [dictation] local_fallback)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l fallback-on-empty -d 'Also fall back locally when a cloud provider returns an empty transcript'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-fallback-on-empty -d 'Do not fall back on empty cloud transcripts (overrides [dictation] fallback_on_empty)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l gguf-streaming -d 'Request native GGUF streaming (currently rejected explicitly)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l translate -d 'Translate non-English speech to English'
complete -c voxtype -n "__fish_voxtype_needs_command" -l gpu-isolation -d 'Run transcription in a subprocess to release GPU memory after each recording'
complete -c voxtype -n "__fish_voxtype_needs_command" -l gpu-required -d 'Fail instead of transcribing on the CPU when a GPU build finds no GPU'
complete -c voxtype -n "__fish_voxtype_needs_command" -l on-demand-loading -d 'Load model on-demand when recording starts instead of keeping it loaded'
complete -c voxtype -n "__fish_voxtype_needs_command" -l eager-processing -d 'Enable eager input processing (transcribe chunks while recording continues)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-whisper-context-optimization -d 'Disable context window optimization for short recordings'
complete -c voxtype -n "__fish_voxtype_needs_command" -l flash-attention -d 'Enable flash attention for reduced GPU memory usage and faster inference'
complete -c voxtype -n "__fish_voxtype_needs_command" -l remote-fallback -d 'Transcribe locally with [whisper] model when the remote server is unreachable (connection, timeout, 5xx, 408, 429), instead of failing'
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-no-verbatim -d 'Remove provider-detected filler words, false starts, and disfluencies'
complete -c voxtype -n "__fish_voxtype_needs_command" -l elevenlabs-verbatim -d 'Preserve filler words, false starts, and disfluencies'
complete -c voxtype -n "__fish_voxtype_needs_command" -l voxtype-cloud-allow-custom-endpoint -d 'Let Voxtype Cloud use a [voxtype-cloud] endpoint other than https://api.voxtype.io. That server receives your license key, so only use this for one you trust (or use VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT=1)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l toggle -d 'Use toggle mode (press to start/stop) instead of push-to-talk (hold to record)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-hotkey -d 'Disable built-in hotkey detection (use compositor keybindings instead)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l audio-feedback -d 'Enable audio feedback sounds (beeps when recording starts/stops)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-audio-feedback -d 'Disable audio feedback sounds'
complete -c voxtype -n "__fish_voxtype_needs_command" -l keep-failed-recordings -d 'Keep the audio of a recording whose transcription failed (default)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-keep-failed-recordings -d 'Don\'t keep the audio of a recording whose transcription failed'
complete -c voxtype -n "__fish_voxtype_needs_command" -l pause-media -d 'Pause MPRIS media players during recording'
complete -c voxtype -n "__fish_voxtype_needs_command" -l duck-media -d 'Lower active media volume during recording instead of pausing it'
complete -c voxtype -n "__fish_voxtype_needs_command" -l dead-input-check -d 'Stop a recording when the microphone delivers only exact digital silence'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-dead-input-check -d 'Keep recording even when the microphone delivers only digital silence'
complete -c voxtype -n "__fish_voxtype_needs_command" -l wait-for-device -d 'Wait for input device warm-up before signaling recording start (overrides a config that disables it; on by default)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-wait-for-device -d 'Start immediately without waiting for input device warm-up'
complete -c voxtype -n "__fish_voxtype_needs_command" -l clipboard -d 'Force clipboard mode (don\'t try to type)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l paste -d 'Force paste mode (clipboard + Ctrl+V)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l restore-clipboard -d 'Restore clipboard after paste mode'
complete -c voxtype -n "__fish_voxtype_needs_command" -l auto-submit -d 'Auto-submit (press Enter) after outputting transcribed text'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-auto-submit -d 'Disable auto-submit (overrides config auto_submit = true)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l fallback-to-clipboard -d 'Fall back to clipboard if typing fails'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-fallback-to-clipboard -d 'Disable clipboard fallback'
complete -c voxtype -n "__fish_voxtype_needs_command" -l keep-undelivered-text -d 'Keep the text of a transcription that could not be delivered (default)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-keep-undelivered-text -d 'Don\'t keep the text of a transcription that could not be delivered'
complete -c voxtype -n "__fish_voxtype_needs_command" -l wtype-shift-prefix -d 'Prefix wtype output with a Shift key press/release'
complete -c voxtype -n "__fish_voxtype_needs_command" -l wait-for-modifier-release -d 'Wait for modifier keys (Ctrl/Alt/Shift/Super) to be released before typing'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-wait-for-modifier-release -d 'Disable waiting for modifier release (overrides config)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l lard-disfluency -d 'Enable English-only trained disfluency cleanup (local model required)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-lard-disfluency -d 'Disable trained disfluency cleanup'
complete -c voxtype -n "__fish_voxtype_needs_command" -l punctuation-casing -d 'Restore punctuation and casing for plain CTC transcription engines'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-punctuation-casing -d 'Disable punctuation and casing restoration (overrides config)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l spoken-punctuation -d 'Enable spoken punctuation conversion (e.g., say "period" to get ".")'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-spoken-punctuation -d 'Disable spoken punctuation conversion (overrides config and environment)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l collapse-restarts -d 'Collapse repeated starts, stutters, and explicit retractions (off by default)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-collapse-restarts -d 'Disable restart collapsing (overrides config and environment)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l repair-sentence-breaks -d 'Repair premature sentence breaks using deterministic rules (off by default)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-repair-sentence-breaks -d 'Disable sentence-break repair (overrides config and environment)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l format-numbers -d 'Format dictated quantities, money, and times (off by default; requires itn)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-format-numbers -d 'Disable number formatting (overrides config and environment)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l shift-enter-newlines -d 'Convert newlines to Shift+Enter instead of regular Enter'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-shift-enter-newlines -d 'Disable Shift+Enter newlines (overrides config)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l smart-auto-submit -d 'Enable smart auto-submit (say "submit" to press Enter)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-smart-auto-submit -d 'Disable smart auto-submit (overrides config)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l filter-fillers -d 'Filter common filler words ("uh", "um", "er", ...) from transcribed text'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-filter-fillers -d 'Disable filler-word filtering (overrides config)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l strip-model-punctuation -d 'Remove the punctuation the model adds, keeping spoken punctuation'
complete -c voxtype -n "__fish_voxtype_needs_command" -l no-strip-model-punctuation -d 'Keep the punctuation the model adds (overrides config)'
complete -c voxtype -n "__fish_voxtype_needs_command" -l vad -d 'Enable Voice Activity Detection (filter silence before transcription)'
complete -c voxtype -n "__fish_voxtype_needs_command" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_needs_command" -s V -l version -d 'Print version'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "daemon" -d 'Run as daemon (default if no command specified)'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "transcribe" -d 'Transcribe an audio file or stdin (`-`)'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "dictate" -d 'Zero-daemon one-shot dictation (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "transcribe-worker" -d 'Internal: Worker process for GPU-isolated transcription Reads audio from stdin, writes transcription result to stdout'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "setup" -d 'Setup and installation utilities'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "doctor" -d 'Check that everything voxtype needs is installed and working'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "advise" -d 'Inspect effective settings and suggest configuration improvements'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "config" -d 'Show or modify configuration'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "info" -d 'Inspect runtime/install information'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "keys" -d 'Save, remove or check cloud engines\' API keys'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "osd" -d 'On-screen display utilities'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "configure" -d 'Open the interactive configuration TUI'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "settings" -d 'Open the graphical settings'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "status" -d 'Show daemon status (for Waybar/polybar integration)'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "stats" -d 'Show dictation stats (words, WPM) parsed from the journal'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "record" -d 'Control recording from external sources (compositor keybindings, scripts)'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "meeting" -d 'Meeting transcription mode'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "paste-last" -d 'Paste your last dictation again, into the focused window'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "cloud" -d 'Voxtype Cloud: start the free tier, check credentials and usage'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "history" -d 'Recover, search and manage dictation history'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "learn" -d 'Teach [text.replacements] from an edited dictation'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "check-update" -d 'Check for updates'
complete -c voxtype -n "__fish_voxtype_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand daemon" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand daemon" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe" -l engine -d 'Override transcription engine' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe" -l raw -d 'Treat input as raw 16 kHz mono s16le PCM instead of WAV'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe" -l plain -d 'Print only the processed transcript to stdout (diagnostics go to stderr)'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe" -l output -d 'Deliver the finished transcript through the configured [output] driver instead of stdout'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -f -a "start" -d 'Start a zero-daemon recording (loads model while you speak, exits after delivery)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -f -a "stop" -d 'Stop the active zero-daemon recording, transcribe, deliver text, and exit'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -f -a "toggle" -d 'Toggle zero-daemon dictation (stop if recording, start otherwise)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -f -a "cancel" -d 'Cancel the active zero-daemon recording without transcribing or delivering text'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -f -a "status" -d 'Print zero-daemon dictation status ("recording" or "idle")'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and not __fish_seen_subcommand_from start stop toggle cancel status help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l exec -d 'Execute a command with the finished transcript appended as its last argument' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l output-mode -d 'Override [output] mode for this dictation (type, clipboard, paste, file)' -r -f -a "type\t'Simulate keyboard typing via the configured driver fallback chain'
clipboard\t'Copy transcription to the clipboard'
paste\t'Copy transcription to the clipboard and paste with Ctrl+V'
file\t'Write transcription to a file (configured [output] file_path or --file)'"
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l file -d 'Write transcription to this file (implies --output-mode file)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l model -d 'Override transcription model for this dictation' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l language -d 'Override transcription language for this dictation (e.g. en, de, auto)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l profile -d 'Use a named profile from config.toml (engine, model, vocabulary, post-processing)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l stdout -d 'Print the finished transcript to stdout instead of typing or pasting'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l foreground -d 'Stay in the foreground instead of detaching a background recorder process'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l no-vad -d 'Disable VAD silence filtering for this dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l no-feedback -d 'Suppress audio feedback cues for this dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from start" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from stop" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from stop" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l exec -d 'Execute a command with the finished transcript appended as its last argument' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l output-mode -d 'Override [output] mode for this dictation (type, clipboard, paste, file)' -r -f -a "type\t'Simulate keyboard typing via the configured driver fallback chain'
clipboard\t'Copy transcription to the clipboard'
paste\t'Copy transcription to the clipboard and paste with Ctrl+V'
file\t'Write transcription to a file (configured [output] file_path or --file)'"
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l file -d 'Write transcription to this file (implies --output-mode file)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l model -d 'Override transcription model for this dictation' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l language -d 'Override transcription language for this dictation (e.g. en, de, auto)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l profile -d 'Use a named profile from config.toml (engine, model, vocabulary, post-processing)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l stdout -d 'Print the finished transcript to stdout instead of typing or pasting'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l foreground -d 'Stay in the foreground instead of detaching a background recorder process'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l no-vad -d 'Disable VAD silence filtering for this dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l no-feedback -d 'Suppress audio feedback cues for this dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from toggle" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from cancel" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from cancel" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from status" -l json -d 'Print status as JSON: {"state":"recording"|"idle"}'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from status" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from help" -f -a "start" -d 'Start a zero-daemon recording (loads model while you speak, exits after delivery)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from help" -f -a "stop" -d 'Stop the active zero-daemon recording, transcribe, deliver text, and exit'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from help" -f -a "toggle" -d 'Toggle zero-daemon dictation (stop if recording, start otherwise)'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from help" -f -a "cancel" -d 'Cancel the active zero-daemon recording without transcribing or delivering text'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from help" -f -a "status" -d 'Print zero-daemon dictation status ("recording" or "idle")'
complete -c voxtype -n "__fish_voxtype_using_subcommand dictate; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -l model -d 'Model name or path (passed from parent process)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -l language -d 'Language code (passed from parent process)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -l threads -d 'Number of threads for inference (passed from parent process)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -l initial-prompt -d 'Initial prompt merged with the recording\'s vocabulary by the parent' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -l translate -d 'Enable translation to English (passed from parent process)'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand transcribe-worker" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l model -d 'Specify which model to download (use with --download). Whisper: tiny, base, small, medium, large-v3, large-v3-turbo (and .en variants). Parakeet/Cohere/GGUF: .gguf filenames shown by `voxtype info models`' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l progress-format -d 'How download progress is reported: human (curl\'s progress bar) or json (one NDJSON event per update on stdout, for a GUI to render)' -r -f -a "human\t''
json\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l download -d 'Download model if missing (shorthand for basic setup)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l quiet -d 'Suppress all output (for scripting/automation)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l no-post-install -d 'Suppress only "Next steps" instructions'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l activate -d 'Also switch the config to use the model, the way the interactive picker does: sets `engine` and `<engine>.model`'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "check" -d 'Check system configuration and dependencies (same report as `voxtype doctor`)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "systemd" -d 'Install voxtype as a systemd user service (Linux)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "icons" -d 'Install bundled Linux tray theme icons (embedded pixmaps work without this)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "waybar" -d 'Show Waybar configuration snippets'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "dms" -d 'DankMaterialShell (DMS) integration'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "omarchy" -d 'Link the packaged Voxtype panel into Omarchy'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "model" -d 'Interactive model selection and download'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "gpu" -d 'Manage GPU acceleration (unified Vulkan backend for Whisper, Parakeet, Cohere, and GGUF)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "remote" -d 'Use a hosted speech-to-text provider with your own API key'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "npu" -d 'Manage Intel NPU acceleration through OpenVINO'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "variant" -d '[Deprecated in 2.0] Single binary; check or clean up leftover 1.x variants'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "onnx" -d '[Deprecated in 2.0] Legacy alias; 2.0 is a single binary without ONNX Runtime'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "parakeet" -d '[Deprecated in 2.0] Hidden alias for \'onnx\' (backwards compatibility)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "compositor" -d 'Compositor integration (fixes modifier key interference)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "first-run" -d 'Choose how to transcribe on a machine with no model: download one or use the cloud'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "calibrate" -d 'Compare local models using your voice and microphone'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "migrate" -d 'Migrate 1.x models, profiles, and leftover multi-binary artifacts to 2.0'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "skill" -d 'Install the voxtype-setup skill for your coding agents'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "browser-extension" -d 'Connect the voxtype browser extension, which names meeting speakers'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "vad" -d 'Download the Silero VAD model for speech detection'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "lard" -d 'Download, install or inspect the optional English LARD disfluency model'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "punctuation" -d 'Download the optional punctuation/casing model'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "osd" -d 'Apply or list OSD recipe presets, or show which OSD frontend runs'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "quickshell" -d 'Install the Quickshell QML tree for the voxtype-osd-quickshell launcher'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and not __fish_seen_subcommand_from check systemd icons waybar dms omarchy model gpu remote npu variant onnx parakeet compositor first-run calibrate migrate skill browser-extension vad lard punctuation osd quickshell help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from check" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from check" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from systemd" -l uninstall -d 'Uninstall the service instead of installing'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from systemd" -l status -d 'Show service status'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from systemd" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from systemd" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from icons" -l uninstall -d 'Remove the installed theme icons'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from icons" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from icons" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from waybar" -l json -d 'Output only the JSON config (for scripting)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from waybar" -l css -d 'Output only the CSS config (for scripting)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from waybar" -l install -d 'Install waybar integration (inject config and CSS)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from waybar" -l uninstall -d 'Uninstall waybar integration (remove config and CSS)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from waybar" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from waybar" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from dms" -l install -d 'Install DMS plugin (create widget directory and QML file)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from dms" -l uninstall -d 'Uninstall DMS plugin (remove widget directory)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from dms" -l qml -d 'Output only the QML content (for scripting)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from dms" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from dms" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l status -d 'Show the link state instead of changing anything'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l json -d 'With --status, print the state as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l replace -d 'Replace your own copy or link (backed up, never deleted)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l remove -d 'Remove voxtype\'s link (never a copy)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l restart-shell -d 'Run omarchy-restart-shell afterwards'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -s y -l yes -d 'Answer yes to prompts (required for --replace without a terminal)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l dismiss-copy -d 'Stop offering to replace your copy ("Not now"); --replace clears it'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from omarchy" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from model" -l set -d 'Set a specific model as default (must already be downloaded)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from model" -l list -d 'List installed models instead of interactive selection'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from model" -l restart -d 'Restart the daemon after changing model (use with --set)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from model" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from model" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from gpu" -l enable -d 'Enable GPU acceleration (auto-detects best backend)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from gpu" -l disable -d 'Disable GPU acceleration (switch back to CPU)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from gpu" -l status -d 'Show current backend status'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from gpu" -l retry -d 'Use the GPU again after voxtype turned it off because it crashed there. Voxtype keeps a GPU that crashed it twice in a day off until the graphics driver changes; run this after fixing the cause, then restart the daemon: systemctl --user restart voxtype'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from gpu" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from gpu" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from remote" -l provider -d 'Provider preset to switch to' -r -f -a "groq\t''
openai\t''
together\t''
mistral\t''
aiapi_network\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from remote" -l list -d 'List the provider presets'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from remote" -l status -d 'Show the remote configuration and where the API key comes from'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from remote" -l disable -d 'Switch Whisper back to local transcription (keeps the preset)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from remote" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from remote" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from npu" -l enable -d 'Enable NPU acceleration and configure OpenVINO'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from npu" -l disable -d 'Disable NPU acceleration and revert to Whisper'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from npu" -l status -d 'Show NPU hardware and configuration status'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from npu" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from npu" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from variant" -l to -d 'Variant binary name (deprecated in 2.0)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from variant" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from variant" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from onnx" -l enable -d 'Show 2.0 single-binary migration guidance'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from onnx" -l disable -d 'Switch config to Whisper'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from onnx" -l status -d 'Show current binary and legacy artifact status'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from onnx" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from onnx" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from parakeet" -l enable
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from parakeet" -l disable
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from parakeet" -l status
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from parakeet" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from parakeet" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from compositor" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from compositor" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from compositor" -f -a "hyprland" -d 'Hyprland compositor configuration'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from compositor" -f -a "sway" -d 'Sway compositor configuration'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from compositor" -f -a "river" -d 'River compositor configuration'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from compositor" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from first-run" -l language -d 'Target language code for language-first model recommendation (e.g. en, fr, de, ru, zh, ja, auto)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from first-run" -l progress-format -d 'Download progress: human, or json for NDJSON events on stdout (the same events as `voxtype setup --download --progress-format json`)' -r -f -a "human\t''
json\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from first-run" -l json -d 'Print the state as JSON: needs_choice, local_model_ready, cloud_configured, recommended {engine, model, download_bytes, reason}'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from first-run" -l download -d 'Download the recommended model and make it the local setup'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from first-run" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from first-run" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l phrases -d 'Custom phrases: a path to a text file (one phrase per line) or a comma/semicolon-separated list' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l candidates -d 'Comma-separated candidate list as engine:model pairs (e.g. whisper:base.en,parakeet:parakeet-ultra-Q8_0.gguf)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l max-candidates -d 'Maximum number of candidate models to evaluate (default: 4)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l timeout-secs -d 'Per-phrase transcription timeout in seconds (default: 30)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l json -d 'Output the calibration report as JSON (for scripts and settings UIs)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l dry-run -d 'Measure and display the recommendation without modifying config.toml'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -s y -l yes -d 'Accept the top recommendation without prompting (ignored with --dry-run)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l keep-recordings -d 'Keep temporary WAV recordings after calibration finishes (deleted by default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l allow-download -d 'Allow downloading shortlisted models that are not yet installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from calibrate" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l accept -d 'Accept an offer by id (parakeet-ultra or format-gguf)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l profile -d 'Target a specific [profiles.<NAME>] section when accepting an offer' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l decline -d 'Keep the current model. With no OFFER, declines every current offer' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l progress-format -d 'Download progress: human, or json for NDJSON events on stdout (the same events as `voxtype setup --download --progress-format json`)' -r -f -a "human\t''
json\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l json -d 'Print migration status (including legacy_artifacts) as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l cleanup -d 'Delete unused 1.x model files from models_dir after confirmation'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l cleanup-binaries -d 'Remove user-writable leftover 1.x binaries/shims/systemd overrides'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l elevate -d 'Also request administrator permission via pkexec to remove unowned root-owned 1.x shims (never touches package-owned or companion files)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -s y -l yes -d 'Accept without asking for confirmation (required without a terminal)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from migrate" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -l target -d 'Install for (or remove from) these agents instead of the ones found' -r -f -a "claude\t''
agents\t''
all\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -l status -d 'Show where the skill is installed and whether it is current'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -l json -d 'With --status, print the state as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -l remove -d 'Remove the skill voxtype installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -l force -d 'Replace or remove a copy you edited, or a different skill at the same path, without asking'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from skill" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -l browser -d 'Only this browser; `all` writes one for every supported browser whether or not it has a profile yet' -r -f -a "chrome\t''
chromium\t''
brave\t''
edge\t''
vivaldi\t''
all\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -l install -d 'Write the host manifests (the default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -l status -d 'Show which browsers are set up and whether events have arrived'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -l json -d 'With --status, print the state as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -l uninstall -d 'Remove the host manifests voxtype wrote'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from browser-extension" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from vad" -l status -d 'Show VAD model status'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from vad" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from vad" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from lard" -l source -d 'Install from a local file instead of downloading (must be the pinned model)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from lard" -l url -d 'Download from this HTTPS URL instead of the Voxtype mirror (must serve the pinned model)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from lard" -l status -d 'Show the installed model and whether the stage is running, without downloading'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from lard" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from lard" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from punctuation" -l status -d 'Show model status without downloading it'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from punctuation" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from punctuation" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l recipe -d 'Recipe name from --list, or a path to a recipe .toml file' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l list -d 'List available recipes'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l dry-run -d 'Show what would change without writing config.toml'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l status -d 'Show the configured OSD frontend, the one that runs, and why'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l json -d 'With --status, print the state as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l use-auto -d 'Set osd.frontend = "auto" and clear a dismissed Quickshell offer'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l dismiss-offer -d 'Dismiss the offer to switch to the Quickshell OSD'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from osd" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l target -d 'Override the install target directory' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l source -d 'Override the QML source directory (otherwise auto-detected)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l bridge -d 'Override the source path of the voxtype-audio-bridge binary' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l bridge-target -d 'Override the symlink location for voxtype-audio-bridge' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l force -d 'Overwrite an existing install at the target'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l print-bindings -d 'Skip the file copy; only print the compositor binding examples'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l skip-bridge -d 'Skip installing the voxtype-audio-bridge symlink'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from quickshell" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "check" -d 'Check system configuration and dependencies (same report as `voxtype doctor`)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "systemd" -d 'Install voxtype as a systemd user service (Linux)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "icons" -d 'Install bundled Linux tray theme icons (embedded pixmaps work without this)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "waybar" -d 'Show Waybar configuration snippets'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "dms" -d 'DankMaterialShell (DMS) integration'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "omarchy" -d 'Link the packaged Voxtype panel into Omarchy'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "model" -d 'Interactive model selection and download'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "gpu" -d 'Manage GPU acceleration (unified Vulkan backend for Whisper, Parakeet, Cohere, and GGUF)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "remote" -d 'Use a hosted speech-to-text provider with your own API key'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "npu" -d 'Manage Intel NPU acceleration through OpenVINO'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "variant" -d '[Deprecated in 2.0] Single binary; check or clean up leftover 1.x variants'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "onnx" -d '[Deprecated in 2.0] Legacy alias; 2.0 is a single binary without ONNX Runtime'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "parakeet" -d '[Deprecated in 2.0] Hidden alias for \'onnx\' (backwards compatibility)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "compositor" -d 'Compositor integration (fixes modifier key interference)'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "first-run" -d 'Choose how to transcribe on a machine with no model: download one or use the cloud'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "calibrate" -d 'Compare local models using your voice and microphone'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "migrate" -d 'Migrate 1.x models, profiles, and leftover multi-binary artifacts to 2.0'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "skill" -d 'Install the voxtype-setup skill for your coding agents'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "browser-extension" -d 'Connect the voxtype browser extension, which names meeting speakers'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "vad" -d 'Download the Silero VAD model for speech detection'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "lard" -d 'Download, install or inspect the optional English LARD disfluency model'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "punctuation" -d 'Download the optional punctuation/casing model'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "osd" -d 'Apply or list OSD recipe presets, or show which OSD frontend runs'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "quickshell" -d 'Install the Quickshell QML tree for the voxtype-osd-quickshell launcher'
complete -c voxtype -n "__fish_voxtype_using_subcommand setup; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand doctor" -l json -d 'Print results as JSON: {ok, errors, warnings, checks: [{id, severity, message, fix}]}. Severity is "ok", "warn" or "error"; ids such as "transcription.model" are stable for scripts'
complete -c voxtype -n "__fish_voxtype_using_subcommand doctor" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand doctor" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -l json -d 'Machine-readable JSON output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -l show-dismissed -d 'Include dismissed and snoozed suggestions in the report'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -f -a "review" -d 'Preview the exact config changes a suggestion would make without writing'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -f -a "apply" -d 'Apply a suggestion to config.toml (preserves comments and saves undo state)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -f -a "dismiss" -d 'Dismiss or snooze a suggestion until its snooze expires or evidence changes'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -f -a "undo" -d 'Restore the previous configuration from the last applied suggestion'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -f -a "benchmark" -d 'Run an optional local benchmark for resident vs subprocess isolation'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and not __fish_seen_subcommand_from review apply dismiss undo benchmark help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from review" -l json -d 'Machine-readable JSON output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from review" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from review" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from apply" -s y -l yes -d 'Apply without prompting for confirmation'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from apply" -l json -d 'Machine-readable JSON output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from apply" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from apply" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from dismiss" -l snooze-days -d 'Snooze for this many days instead of dismissing permanently' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from dismiss" -l json -d 'Machine-readable JSON output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from dismiss" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from dismiss" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from undo" -l json -d 'Machine-readable JSON output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from undo" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from undo" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from benchmark" -l timeout-secs -d 'Maximum seconds to wait before timing out' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from benchmark" -l consent -d 'Confirm consent to run a local synthetic-audio benchmark'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from benchmark" -l clear -d 'Delete any previously stored local benchmark results'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from benchmark" -l json -d 'Machine-readable JSON output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from benchmark" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from benchmark" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from help" -f -a "review" -d 'Preview the exact config changes a suggestion would make without writing'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from help" -f -a "apply" -d 'Apply a suggestion to config.toml (preserves comments and saves undo state)'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from help" -f -a "dismiss" -d 'Dismiss or snooze a suggestion until its snooze expires or evidence changes'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from help" -f -a "undo" -d 'Restore the previous configuration from the last applied suggestion'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from help" -f -a "benchmark" -d 'Run an optional local benchmark for resident vs subprocess isolation'
complete -c voxtype -n "__fish_voxtype_using_subcommand advise; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "select-model" -d 'Switch to an installed model and its engine in one write, without downloading or restarting'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "validate-selection" -d 'Check the active engine/model/backend and acceleration backend without loading audio'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "set" -d 'Set a single configuration value in the on-disk config file'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "unset" -d 'Remove a configuration value, restoring its built-in default'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "rename-profile" -d 'Rename a profile, keeping its settings and the profile modifier keys that name it'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "get" -d 'Print resolved configuration values'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "schema" -d 'Describe every settable configuration key'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and not __fish_seen_subcommand_from select-model validate-selection set unset rename-profile get schema help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from select-model" -l language -d 'Explicit GGUF language hint (engine gguf only); omitted preserves a compatible saved hint' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from select-model" -l keep-source -d 'Make the model the local setup\'s without moving [dictation] source, so dictation keeps using the cloud when it is on Cloud'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from select-model" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from select-model" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from validate-selection" -l require-idle -d 'Refuse while a running daemon is busy or its idle state cannot be verified'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from validate-selection" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from validate-selection" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from set" -l stdin -d 'Read the new value from stdin (trimmed) so secrets stay out of process arguments'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from set" -l json -d 'Print the outcome as JSON on stdout: key, value, path, restart_required, warning, changed. Errors stay on stderr with the same exit codes'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from set" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from unset" -l json -d 'Print the outcome as JSON on stdout (the `config set --json` shape)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from unset" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from unset" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from rename-profile" -l json -d 'Print the outcome as JSON on stdout: {"old", "new", "path"}'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from rename-profile" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from rename-profile" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from get" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from get" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from get" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from schema" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from schema" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from schema" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "select-model" -d 'Switch to an installed model and its engine in one write, without downloading or restarting'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "validate-selection" -d 'Check the active engine/model/backend and acceleration backend without loading audio'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "set" -d 'Set a single configuration value in the on-disk config file'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "unset" -d 'Remove a configuration value, restoring its built-in default'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "rename-profile" -d 'Rename a profile, keeping its settings and the profile modifier keys that name it'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "get" -d 'Print resolved configuration values'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "schema" -d 'Describe every settable configuration key'
complete -c voxtype -n "__fish_voxtype_using_subcommand config; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "variants" -d '[Deprecated in 2.0] Show single-binary status (2.0 removed 1.x multi-binary variants)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "devices" -d 'List audio capture devices'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "models" -d 'List downloadable models per engine and which are installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "accel" -d 'Report whether the running daemon is GPU-accelerated'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "engines" -d 'List transcription engines and which are compiled into this binary'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "presets" -d 'List the hosted provider presets for Whisper remote mode'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "recommend" -d 'Recommend the best local model for a language on this machine\'s hardware'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "styles" -d 'List installed OSD styles (Quickshell frontend)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and not __fish_seen_subcommand_from variants devices models accel engines presets recommend styles help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from variants" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from variants" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from variants" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from devices" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from devices" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from devices" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from models" -l engine -d 'Restrict output to one engine' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from models" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from models" -l verify -d 'Also hash installed models against available publisher checksums or recorded manifests. Thorough and slow: it reads every byte of every model, which is minutes for a full models directory'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from models" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from models" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from accel" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from accel" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from accel" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from engines" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from engines" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from engines" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from presets" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from presets" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from presets" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from recommend" -l language -d 'Target language code (e.g. en, fr, de, ru, zh, ja, auto). Defaults to the configured dictation language or `auto`' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from recommend" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from recommend" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from recommend" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from styles" -l json -d 'Emit machine-readable JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from styles" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from styles" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "variants" -d '[Deprecated in 2.0] Show single-binary status (2.0 removed 1.x multi-binary variants)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "devices" -d 'List audio capture devices'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "models" -d 'List downloadable models per engine and which are installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "accel" -d 'Report whether the running daemon is GPU-accelerated'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "engines" -d 'List transcription engines and which are compiled into this binary'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "presets" -d 'List the hosted provider presets for Whisper remote mode'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "recommend" -d 'Recommend the best local model for a language on this machine\'s hardware'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "styles" -d 'List installed OSD styles (Quickshell frontend)'
complete -c voxtype -n "__fish_voxtype_using_subcommand info; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -f -a "set" -d 'Save a cloud engine\'s API key, read from standard input'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -f -a "remove" -d 'Remove the key file `keys set` wrote for an engine or preset'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -f -a "check" -d 'Test a provider or preset\'s API key with a short silent clip'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -f -a "status" -d 'Show where each cloud engine\'s API key comes from, never the key'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and not __fish_seen_subcommand_from set remove check status help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from set" -l json -d 'Machine-readable output'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from set" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from remove" -l json -d 'Machine-readable output'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from remove" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from remove" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from check" -l json -d 'Machine-readable output'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from check" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from check" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable output'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from status" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from help" -f -a "set" -d 'Save a cloud engine\'s API key, read from standard input'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from help" -f -a "remove" -d 'Remove the key file `keys set` wrote for an engine or preset'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from help" -f -a "check" -d 'Test a provider or preset\'s API key with a short silent clip'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from help" -f -a "status" -d 'Show where each cloud engine\'s API key comes from, never the key'
complete -c voxtype -n "__fish_voxtype_using_subcommand keys; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and not __fish_seen_subcommand_from preview help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and not __fish_seen_subcommand_from preview help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and not __fish_seen_subcommand_from preview help" -f -a "preview" -d 'Show a sample of the on-screen display without recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and not __fish_seen_subcommand_from preview help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l frontend -d 'OSD frontend to show (default: [osd] frontend)' -r -f -a "auto\t''
gtk4\t''
native\t''
quickshell\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l layout -d 'Layout preset (Quickshell frontend)' -r -f -a "compact\t''
wide\t''
minimal\t''
tile\t''
orb\t''
pill\t''
shell\t''
custom\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l position -d 'Screen anchor' -r -f -a "bottom-center\t''
top-center\t''
bottom-left\t''
bottom-right\t''
top-left\t''
top-right\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l palette -d 'Palette source (Quickshell frontend)' -r -f -a "omarchy\t''
fallback\t''
package\t''
custom\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l width-px -d 'Surface width in physical pixels' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l height-px -d 'Surface height in physical pixels' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l margin-px -d 'Margin from the screen edge in physical pixels' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l opacity -d 'Background opacity, 0.0 to 1.0' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l gain -d 'Visual gain applied to the waveform' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l duration -d 'Close the sample after this many seconds; 0 keeps it until it is stopped' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l stop -d 'Dismiss the sample on screen without starting another'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l probe -d 'Report whether a sample can be shown, and why not when it cannot'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l json -d 'With --probe, print machine-readable JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from preview" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from help" -f -a "preview" -d 'Show a sample of the on-screen display without recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand osd; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand configure" -l force-package-mode -d 'Render as if installed from a package (for testing source builds)'
complete -c voxtype -n "__fish_voxtype_using_subcommand configure" -l probe-audio-devices -d 'Print detected audio input devices (one per line) and exit. Used internally by the TUI to probe devices in a subprocess, so an ALSA hang or crash during probing can\'t take the TUI with it'
complete -c voxtype -n "__fish_voxtype_using_subcommand configure" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand configure" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand settings" -l section -d 'Open on this section, such as Audio, Output or Profiles' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand settings" -l setup -d 'Open the Engine section on the local or the cloud setup' -r -f -a "local\t''
cloud\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand settings" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand settings" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand status" -l format -d 'Output format: "text" (default) or "json" (for Waybar)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand status" -l icon-theme -d 'Icon theme for JSON output (emoji, nerd-font, material, phosphor, codicons, omarchy, minimal, dots, arrows, text, or path to custom theme)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand status" -l follow -d 'Continuously output status changes as JSON (for Waybar exec)'
complete -c voxtype -n "__fish_voxtype_using_subcommand status" -l extended -d 'Include extended info in JSON (model, device, backend)'
complete -c voxtype -n "__fish_voxtype_using_subcommand status" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand stats" -l lines -d 'How many recent dictations to list' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand stats" -l format -d 'Output format: "text" (default) or "json"' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand stats" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand stats" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -f -a "start" -d 'Start recording (send SIGUSR1 to daemon)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -f -a "stop" -d 'Stop recording and transcribe (send SIGUSR2 to daemon)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -f -a "toggle" -d 'Toggle recording state'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -f -a "cancel" -d 'Cancel current recording or transcription (discard without output)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and not __fish_seen_subcommand_from start stop toggle cancel help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l file -d 'Write transcription to a file Use --file alone to use file_path from config, or --file=path.txt for explicit path' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l model -d 'Use a specific model for this transcription (e.g., large-v3-turbo)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l language -d 'Transcribe this recording in this language (e.g., en, de, auto)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l profile -d 'Use a named profile: its engine (local, cloud or a name), model, language and streaming, vocabulary and post-processing (e.g., --profile code)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l exec -d 'With `--oneshot`, execute a command with the transcript appended as its last argument' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l type -d 'Override output mode to simulate keyboard typing'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l clipboard -d 'Override output mode to clipboard only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l paste -d 'Override output mode to paste (clipboard + Ctrl+V)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l auto-submit -d 'Auto-submit (press Enter) after this transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l no-auto-submit -d 'Disable auto-submit for this transcription (overrides config)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l shift-enter-newlines -d 'Use Shift+Enter for newlines in this transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l no-shift-enter-newlines -d 'Disable Shift+Enter newlines for this transcription (overrides config)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l no-osd -d 'Suppress the on-screen display for this recording only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l no-feedback -d 'Suppress audio feedback tones for this recording only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l smart-auto-submit -d 'Enable smart auto-submit for this recording (say "submit" to press Enter)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l no-smart-auto-submit -d 'Disable smart auto-submit for this recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l stdout -d 'With `--oneshot`, print the finished transcript to stdout (runs in foreground)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l foreground -d 'With `--oneshot`, stay in the foreground instead of detaching'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l no-vad -d 'With `--oneshot`, disable VAD silence filtering for this recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from start" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l timeout -d 'With --wait, give up after this many seconds' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l wait-file -d 'With --wait, the transcript path to wait on' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l type -d 'Override output mode to simulate keyboard typing'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l clipboard -d 'Override output mode to clipboard only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l paste -d 'Override output mode to paste (clipboard + Ctrl+V)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l wait -d 'Block until the transcription is final instead of returning as soon as the daemon has been signalled'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l json -d 'With --wait, print one JSON object describing the outcome'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from stop" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l file -d 'Write transcription to a file Use --file alone to use file_path from config, or --file=path.txt for explicit path' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l model -d 'Use a specific model for this transcription (e.g., large-v3-turbo)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l language -d 'Transcribe this recording in this language (e.g., en, de, auto)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l profile -d 'Use a named profile: its engine (local, cloud or a name), model, language and streaming, vocabulary and post-processing (e.g., --profile code)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l exec -d 'With `--oneshot`, execute a command with the transcript appended as its last argument' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l type -d 'Override output mode to simulate keyboard typing'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l clipboard -d 'Override output mode to clipboard only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l paste -d 'Override output mode to paste (clipboard + Ctrl+V)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l auto-submit -d 'Auto-submit (press Enter) after this transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l no-auto-submit -d 'Disable auto-submit for this transcription (overrides config)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l shift-enter-newlines -d 'Use Shift+Enter for newlines in this transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l no-shift-enter-newlines -d 'Disable Shift+Enter newlines for this transcription (overrides config)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l no-osd -d 'Suppress the on-screen display for this recording only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l no-feedback -d 'Suppress audio feedback tones for this recording only'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l smart-auto-submit -d 'Enable smart auto-submit for this recording (say "submit" to press Enter)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l no-smart-auto-submit -d 'Disable smart auto-submit for this recording (overrides config)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l stdout -d 'With `--oneshot`, print the finished transcript to stdout (runs in foreground)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l foreground -d 'With `--oneshot`, stay in the foreground instead of detaching'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l no-vad -d 'With `--oneshot`, disable VAD silence filtering for this recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from toggle" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from cancel" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from cancel" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from help" -f -a "start" -d 'Start recording (send SIGUSR1 to daemon)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from help" -f -a "stop" -d 'Stop recording and transcribe (send SIGUSR2 to daemon)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from help" -f -a "toggle" -d 'Toggle recording state'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from help" -f -a "cancel" -d 'Cancel current recording or transcription (discard without output)'
complete -c voxtype -n "__fish_voxtype_using_subcommand record; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "start" -d 'Start a new meeting transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "stop" -d 'Stop the current meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "pause" -d 'Pause the current meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "resume" -d 'Resume a paused meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "status" -d 'Show meeting status'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "list" -d 'List past meetings'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "export" -d 'Export a meeting transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "share" -d 'Share a meeting\'s summary and notes, and optionally its transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "actions" -d 'List a meeting\'s action items, or send them to Todoist or as Omarchy reminders'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "show" -d 'Show meeting details'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "delete" -d 'Delete a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "recover" -d 'Finish or discard meetings the daemon never finished'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "calendar" -d 'Meeting titles from your calendar: the private iCal link'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "title" -d 'Give a meeting a new title'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "label" -d 'Label a speaker in a meeting transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "suggest" -d 'Check for a call and say whether voxtype would offer to record it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "reassign" -d 'Move one transcript line to another speaker'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "edit" -d 'Correct the text of one transcript line'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "delete-line" -d 'Hide one transcript line, or bring it back'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "announcement" -d 'Show the recording announcement\'s voice, or download the Jessica voice'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "notice" -d 'Show the recording-consent notice, or acknowledge it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "notes" -d 'Read or write a meeting\'s notes'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "annotate" -d 'Attach a note or highlight to one transcript line'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "play" -d 'Play a meeting\'s kept audio from a line or a time'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "search" -d 'Search across meetings'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "my-name" -d 'Show the name meetings use for you, or a suggestion for it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "waveform" -d 'Peak levels of a meeting\'s kept audio, for drawing a waveform'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "view" -d 'Open the live meeting view'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "import" -d 'Import a recording made elsewhere as a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "retranscribe" -d 'Transcribe a meeting again from its kept audio'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "summarize" -d 'Generate an AI summary of a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "ask" -d 'Ask a question about a meeting, during or after it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "watch" -d 'Watch the meeting in the terminal'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "soundcheck" -d 'Check the meeting microphone and loopback levels without recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "speaker-host" -d 'Native messaging host for the voxtype browser extension (started by the browser, not by hand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "assistant" -d 'Choose and allow the agent that answers questions and writes summaries'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "todoist" -d 'Connect a Todoist account for `meeting actions --send todoist`'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and not __fish_seen_subcommand_from start stop pause resume status list export share actions show delete recover calendar title label suggest reassign edit delete-line announcement notice notes annotate play search my-name waveform view import retranscribe summarize ask watch soundcheck speaker-host assistant todoist help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -s t -l title -d 'Meeting title (optional)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l engine -d 'Transcription engine for this meeting (default: the configured engine). Without --model it uses that engine\'s configured model' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l model -d 'Model for this meeting, as `voxtype info models` lists it. Its engine is implied, so --engine is optional' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l language -d 'Language hint for this meeting, for engines and checkpoints that take one (multilingual Whisper, Cohere)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l url -d 'Link to the call, stored with the meeting and shown by `meeting show` and exports' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l window-title -d 'A title taken from the call\'s window, as call detection gives it. Unlike --title, a title from your calendar replaces it' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l diarization -d 'Diarization backend override for this meeting only' -r -f -a "simple\t''
ml\t''
hybrid\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l announcement-file -d 'Audio file (WAV, FLAC or Ogg) to announce with instead of the built-in clip, for your own wording or language. Falls back to `[meeting] announcement_file` (VOXTYPE_MEETING_ANNOUNCEMENT_FILE)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l announcement-voice -d 'Voice of the built-in announcement for this meeting: kokoro (built in) or jessica (an ElevenLabs voice, downloaded once; see `voxtype meeting announcement`). Falls back to `[meeting] announcement_voice` (VOXTYPE_MEETING_ANNOUNCEMENT_VOICE)' -r -f -a "kokoro\t''
jessica\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l announcement-volume -d 'How loud the people on the call hear the announcement in this meeting, as a linear gain from 0.0 (silent) to 1.0 (the clip at full level). 0.5 is about 6 dB down; about 0.3 (10 dB down) sounds roughly half as loud. Your own speakers\' copy follows your mixer. Falls back to `[meeting] announcement_volume` (VOXTYPE_MEETING_ANNOUNCEMENT_VOLUME), 0.5 by default' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l speaker-names -d 'Name remote speakers from the voxtype browser extension in this meeting: auto names them whenever the extension reports who Zoom or Google Meet on the web shows as talking, and does nothing without it; off ignores the extension. Names you give by hand always win. Falls back to `[meeting] speaker_names` (VOXTYPE_MEETING_SPEAKER_NAMES), auto by default. Set the extension up with `voxtype setup browser-extension`' -r -f -a "auto\t''
off\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l speaker-events -d 'The browser extension\'s event file to read in this meeting. Falls back to `[meeting] speaker_events_path` (VOXTYPE_MEETING_SPEAKER_EVENTS), else meeting-speakers.ndjson in voxtype\'s runtime directory' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l announce -d 'Announce the recording when the meeting starts: "This meeting is being recorded and transcribed with Voxtype", mixed into the call app\'s microphone so the others on the call hear it, and played on your speakers. Waits up to two minutes for a call app to open the mic; without one it plays only on your speakers, and `meeting status` says so. A courtesy, not consent: you remain responsible for the laws on recording calls'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l no-announce -d 'Do not announce this meeting, whatever the config says'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from start" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from stop" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from stop" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from pause" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from pause" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from resume" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from resume" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from status" -l json -d 'Output as JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from status" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from list" -s l -l limit -d 'Maximum number of meetings to show' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from list" -l json -d 'Output as JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from list" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -s f -l format -d 'Output format; md and txt also work for markdown and text' -r -f -a "markdown\t''
text\t''
json\t''
srt\t''
vtt\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -s o -l output -d 'Output file path (default: stdout)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -l timestamps -d 'Include timestamps in output'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -l speakers -d 'Include speaker labels in output'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -l metadata -d 'Include metadata header in output'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from export" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -s f -l format -d 'How to write it: md (markdown), txt (text) or html. Email always sends text' -r -f -a "md\t''
markdown\t''
txt\t''
text\t''
html\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -l to -d 'Where to send it: clipboard, file, email or command' -r -f -a "clipboard\t''
file\t''
email\t''
command\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -s o -l output -d 'For --to file: the file to write, or a folder to write a new file in (default: [meeting.share] folder)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -l command -d 'For --to command: the shell command to pipe the share to, instead of [meeting.share] command' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -l transcript -d 'Include the transcript after the notes'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -l preview -d 'Print what would be shared and send nothing'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -l json -d 'Output as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from share" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l send -d 'Send the items: todoist or reminder' -r -f -a "todoist\t''
reminder\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l pick -d 'Only these items, by number: 1,3 or 2-4' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l in -d 'For reminders: minutes until they go off, instead of [meeting.actions] remind_in_mins' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l project -d 'For Todoist: the project ID to add tasks to, instead of [meeting.actions] todoist_project_id (default: Inbox)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l all -d 'Every item (the default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l mine -d 'Only your own items: owned by You or [meeting] my_name'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l resend -d 'Send again items already sent there'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l json -d 'Output as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from actions" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from show" -l json -d 'Output as JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from show" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete" -s f -l force -d 'Skip confirmation prompt'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from recover" -l finish -d 'Finish this meeting (ID or unique prefix)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from recover" -l discard -d 'Delete this meeting and its folder (ID or unique prefix)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from recover" -l json -d 'Output as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from recover" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from recover" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from calendar" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from calendar" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from calendar" -f -a "set-ics" -d 'Set your calendar\'s private iCal link'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from calendar" -f -a "clear" -d 'Forget the iCal link and the events fetched from it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from calendar" -f -a "status" -d 'Show where meeting titles come from, and the next event'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from calendar" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from title" -l json -d 'Output as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from title" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from title" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from label" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from label" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from suggest" -l dry-run -d 'Print decisions only; never show a notification or start a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from suggest" -l watch -d 'Keep running and print each decision'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from suggest" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from suggest" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from reassign" -l reset -d 'Give the segment back to the speaker the diarizer assigned'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from reassign" -l json -d 'Print the updated segment as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from reassign" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from reassign" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from edit" -l reset -d 'Restore the text as transcribed'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from edit" -l json -d 'Print the updated segment as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from edit" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from edit" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete-line" -l restore -d 'Bring the line back'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete-line" -l json -d 'Print the segment as JSON (with "deleted": true when hidden)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete-line" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from delete-line" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from announcement" -l voice -d 'Prepare this voice now: jessica downloads it (once), kokoro is built in and needs nothing' -r -f -a "kokoro\t''
jessica\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from announcement" -l json -d 'Output as JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from announcement" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from announcement" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notice" -l ack -d 'Record that you have read the notice, so it is no longer shown'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notice" -l json -d 'Output as JSON: {"notice", "acknowledged", "acknowledged_at"}'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notice" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notice" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notes" -l append -d 'Add TEXT as a new line at the end of the notes' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notes" -l set-file -d 'Replace the notes with the contents of PATH ("-" reads stdin)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notes" -l json -d 'Print {meeting_id, notes, updated_at} as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notes" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from notes" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from annotate" -l highlight -d 'Highlight the line, with or without a note'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from annotate" -l remove -d 'Remove the line\'s annotation'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from annotate" -l json -d 'Print the updated segment as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from annotate" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from annotate" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l segment -d 'Start at this transcript segment (its `id` in `meeting show --json`)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l at -d 'Start this far into the meeting: seconds (95), mm:ss (1:35) or hh:mm:ss' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l track -d 'Track to play: mixed (both sides), mic (you) or loopback (the others)' -r -f -a "mixed\t''
mic\t''
loopback\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l stop -d 'Stop the playback that is running'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l status -d 'Report the playback that is running, or the last one'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l json -d 'Print the result as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from play" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from search" -s l -l limit -d 'Show at most this many matches' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from search" -l speaker -d 'Only lines spoken by this speaker, as shown in the transcript (case-insensitive). Your `[meeting] my_name` also finds "You"' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from search" -l since -d 'Only meetings started on or after this date (2026-11-01) or time (2026-11-01T09:00:00Z)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from search" -l json -d 'Output as JSON instead of human-readable text'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from search" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from search" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from my-name" -l json -d 'Output as JSON: {"my_name": ..., "suggestion": ...}'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from my-name" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from my-name" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from waveform" -l buckets -d 'How many buckets to split the meeting into (1 to 100000). Each is a whole number of milliseconds, so there can be fewer' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from waveform" -l json -d 'Print the result as JSON: {"duration_ms", "bucket_ms", "mic": [...], "loopback": [...] or null, "mic_track"}'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from waveform" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from waveform" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l ask-id -d 'A saved answer to show on the Ask tab' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l tab -d 'Tab to open on' -r -f -a "transcript\t''
notes\t''
ask\t''
summary\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l ask -d 'Ask a quick question: the last five minutes, what the last remote speaker just said, or the action items so far' -r -f -a "last-5m\t''
last-speaker\t''
actions\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l no-open -d 'Do not open the view (with --ask, the answer is a notification)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l minimize -d 'Collapse the view to its pill (opening it as one if it is closed)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l expand -d 'Expand the pill back to the full view'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from view" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -s t -l title -d 'Meeting title (default: the file name)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l engine -d 'Transcription engine (default: the configured engine)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l model -d 'Model, as `voxtype info models` lists it; implies its engine' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l language -d 'Language hint for engines that take one' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l date -d 'When the recording started, RFC 3339 (default: the file\'s creation_time tag, else its modification time)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l channels -d 'How channels map to sides: `mono` (mix them all, the default), or one of mic, loopback or ignore per channel, comma-separated' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l diarization -d 'Diarization backend for this import (default: the configured one)' -r -f -a "simple\t''
ml\t''
hybrid\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l json -d 'Print progress and the result as JSON lines'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from import" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l engine -d 'Transcription engine (default: the configured engine)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l model -d 'Model, as `voxtype info models` lists it; implies its engine' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l language -d 'Language hint for engines that take one' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l diarization -d 'Diarization backend for this run (default: the configured one)' -r -f -a "simple\t''
ml\t''
hybrid\t''"
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l keep-edits -d 'Carry speaker moves, text corrections and deleted lines over to the new lines they overlap (the default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l discard-edits -d 'Drop speaker moves, text corrections and deleted lines'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l json -d 'Print progress and the result as JSON lines'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from retranscribe" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -s f -l format -d 'Output format: text, json, or markdown' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -s o -l output -d 'Output file path (default: stdout)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -l agent -d 'Agent to use for this summary (claude, codex or pi)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -l regenerate -d 'Write a new summary even if the meeting already has one'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -l local -d 'Use the local model (Ollama) instead of an agent'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from summarize" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -l last -d 'Only consider the end of the transcript: 5m, 90s, 1h, 2m30s, or a number of minutes' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -l agent -d 'Agent to use for this question (claude, codex or pi)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -l json -d 'Print JSON events (one per line) instead of plain text'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -l notify -d 'Also show the answer as a desktop notification. Its Open action raises the meeting view on the Ask tab, or runs [meeting.assistant] open_command when that is set'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -l local -d 'Use the local model (Ollama) instead of an agent'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from ask" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from watch" -l json -d 'Print the live events as NDJSON instead of drawing the screen'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from watch" -l levels -d 'Print the microphone and loopback level events as NDJSON (with --json, alongside every other event)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from watch" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from watch" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from soundcheck" -l seconds -d 'How long to run, in seconds (1 to 600)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from soundcheck" -l json -d 'Print NDJSON events instead of meters'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from soundcheck" -l stop -d 'Stop a running sound check'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from soundcheck" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from soundcheck" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from speaker-host" -l events -d 'The event file to append to. Falls back to `[meeting] speaker_events_path` (VOXTYPE_MEETING_SPEAKER_EVENTS)' -r -F
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from speaker-host" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from speaker-host" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from assistant" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from assistant" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from assistant" -f -a "allow" -d 'Allow meeting transcripts to go to an agent'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from assistant" -f -a "revoke" -d 'Stop sending meeting transcripts to an agent'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from assistant" -f -a "status" -d 'Show which agent answers, what was found, and consent per agent'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from assistant" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from todoist" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from todoist" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from todoist" -f -a "connect" -d 'Connect your Todoist account in the browser'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from todoist" -f -a "disconnect" -d 'Forget the Todoist connection on this machine'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from todoist" -f -a "status" -d 'Show whether Todoist is connected'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from todoist" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "start" -d 'Start a new meeting transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "stop" -d 'Stop the current meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "pause" -d 'Pause the current meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "resume" -d 'Resume a paused meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "status" -d 'Show meeting status'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "list" -d 'List past meetings'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "export" -d 'Export a meeting transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "share" -d 'Share a meeting\'s summary and notes, and optionally its transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "actions" -d 'List a meeting\'s action items, or send them to Todoist or as Omarchy reminders'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show meeting details'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "delete" -d 'Delete a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "recover" -d 'Finish or discard meetings the daemon never finished'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "calendar" -d 'Meeting titles from your calendar: the private iCal link'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "title" -d 'Give a meeting a new title'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "label" -d 'Label a speaker in a meeting transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "suggest" -d 'Check for a call and say whether voxtype would offer to record it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "reassign" -d 'Move one transcript line to another speaker'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "edit" -d 'Correct the text of one transcript line'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "delete-line" -d 'Hide one transcript line, or bring it back'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "announcement" -d 'Show the recording announcement\'s voice, or download the Jessica voice'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "notice" -d 'Show the recording-consent notice, or acknowledge it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "notes" -d 'Read or write a meeting\'s notes'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "annotate" -d 'Attach a note or highlight to one transcript line'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "play" -d 'Play a meeting\'s kept audio from a line or a time'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "search" -d 'Search across meetings'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "my-name" -d 'Show the name meetings use for you, or a suggestion for it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "waveform" -d 'Peak levels of a meeting\'s kept audio, for drawing a waveform'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "view" -d 'Open the live meeting view'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "import" -d 'Import a recording made elsewhere as a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "retranscribe" -d 'Transcribe a meeting again from its kept audio'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "summarize" -d 'Generate an AI summary of a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "ask" -d 'Ask a question about a meeting, during or after it'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "watch" -d 'Watch the meeting in the terminal'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "soundcheck" -d 'Check the meeting microphone and loopback levels without recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "speaker-host" -d 'Native messaging host for the voxtype browser extension (started by the browser, not by hand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "assistant" -d 'Choose and allow the agent that answers questions and writes summaries'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "todoist" -d 'Connect a Todoist account for `meeting actions --send todoist`'
complete -c voxtype -n "__fish_voxtype_using_subcommand meeting; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand paste-last" -l delay-ms -d 'Wait this long before typing, so the binding\'s keys are released' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand paste-last" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand paste-last" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -f -a "trial" -d 'Start Voxtype Cloud\'s free tier on this computer'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -f -a "status" -d 'Show the license key\'s source, the token and the device ID'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -f -a "device-id" -d 'Print this computer\'s device ID and what it is made from'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -f -a "plans" -d 'Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and not __fish_seen_subcommand_from trial status device-id plans help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from trial" -s y -l yes -d 'Do not ask; the caller has already shown the device ID notice'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from trial" -l bridge -d 'Use the cloud only while the local model downloads'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from trial" -l no-activate -d 'Start the trial but leave the config unchanged'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from trial" -l json -d 'Print the result as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from trial" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from trial" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from status" -l online -d 'Also ask the service for this month\'s usage'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from status" -l json -d 'Print the result as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from status" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from device-id" -l json -d 'Print the result as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from device-id" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from device-id" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from plans" -l json -d 'Print the result as JSON'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from plans" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from plans" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from help" -f -a "trial" -d 'Start Voxtype Cloud\'s free tier on this computer'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from help" -f -a "status" -d 'Show the license key\'s source, the token and the device ID'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from help" -f -a "device-id" -d 'Print this computer\'s device ID and what it is made from'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from help" -f -a "plans" -d 'Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)'
complete -c voxtype -n "__fish_voxtype_using_subcommand cloud; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -s n -l limit -d 'Number of recent dictations to show' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -l failed -d 'Only unsuccessful dictations'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "view" -d 'Open the history window, or a terminal reader when no window is installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "list" -d 'List recent dictations, newest first (the default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "search" -d 'Search dictations and meetings by their words'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "show" -d 'Show one dictation in full, with its automatic edits'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "copy" -d 'Copy a dictation\'s text to the clipboard (the most recent when no ID)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "paste" -d 'Send a dictation\'s text again through the normal output path'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "correct" -d 'Set your own correction of a dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "delete" -d 'Delete one dictation from history and the search index'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "clear" -d 'Delete whole days of history'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "pause" -d 'Stop recording dictations until `voxtype history resume`'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "resume" -d 'Start recording dictations again after `voxtype history pause`'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "enable" -d 'Turn history on (sets history.enabled = true)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "disable" -d 'Turn history off (sets history.enabled = false); keeps what is stored'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "rule" -d 'Always type a misheard word or phrase your way (adds a text replacement)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "retention" -d 'Set how many days of history to keep (sets history.retention_days)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "status" -d 'Whether history is on, paused, and how much it holds'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "reindex" -d 'Rebuild the search index from the day files'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and not __fish_seen_subcommand_from view list search show copy paste correct delete clear pause resume enable disable rule retention status reindex help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from view" -l tui -d 'Explicitly use the terminal viewer'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from view" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from view" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from view" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from list" -s n -l limit -d 'How many to show' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from list" -l failed -d 'Only dictations that failed, were cancelled or heard no speech'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from list" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from list" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from search" -s n -l limit -d 'Most results to show' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from search" -l since -d 'Only from this date on (YYYY-MM-DD)' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from search" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from search" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from search" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from show" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from show" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from copy" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from copy" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from copy" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from paste" -l delay-ms -d 'Wait this long before typing, to focus the target window' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from paste" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from paste" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from paste" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from correct" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from correct" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from correct" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from delete" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from delete" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from delete" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from clear" -l before -d 'Only days before this date (YYYY-MM-DD); without it, everything' -r
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from clear" -s y -l yes -d 'Don\'t ask for confirmation (required when not on a terminal)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from clear" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from clear" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from clear" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from pause" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from pause" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from pause" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from resume" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from resume" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from resume" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from enable" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from enable" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from enable" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from disable" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from disable" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from disable" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from rule" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from rule" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from rule" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from retention" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from retention" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from retention" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from status" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from status" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from reindex" -l json -d 'Machine-readable output (accepted by every subcommand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from reindex" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from reindex" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "view" -d 'Open the history window, or a terminal reader when no window is installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "list" -d 'List recent dictations, newest first (the default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "search" -d 'Search dictations and meetings by their words'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "show" -d 'Show one dictation in full, with its automatic edits'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "copy" -d 'Copy a dictation\'s text to the clipboard (the most recent when no ID)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "paste" -d 'Send a dictation\'s text again through the normal output path'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "correct" -d 'Set your own correction of a dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "delete" -d 'Delete one dictation from history and the search index'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "clear" -d 'Delete whole days of history'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "pause" -d 'Stop recording dictations until `voxtype history resume`'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "resume" -d 'Start recording dictations again after `voxtype history pause`'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "enable" -d 'Turn history on (sets history.enabled = true)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "disable" -d 'Turn history off (sets history.enabled = false); keeps what is stored'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "rule" -d 'Always type a misheard word or phrase your way (adds a text replacement)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "retention" -d 'Set how many days of history to keep (sets history.retention_days)'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "status" -d 'Whether history is on, paused, and how much it holds'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "reindex" -d 'Rebuild the search index from the day files'
complete -c voxtype -n "__fish_voxtype_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand learn" -l from-selection -d 'Read corrected text from the Wayland primary selection (default). Falls back to the clipboard if the selection is empty'
complete -c voxtype -n "__fish_voxtype_using_subcommand learn" -l from-clipboard -d 'Read corrected text from the clipboard'
complete -c voxtype -n "__fish_voxtype_using_subcommand learn" -l from-stdin -d 'Read corrected text from stdin'
complete -c voxtype -n "__fish_voxtype_using_subcommand learn" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand learn" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand check-update" -l oneshot -d 'Zero-daemon one-shot mode for `record` and `status` (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand check-update" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "daemon" -d 'Run as daemon (default if no command specified)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "transcribe" -d 'Transcribe an audio file or stdin (`-`)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "dictate" -d 'Zero-daemon one-shot dictation (0 MB idle RAM)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "transcribe-worker" -d 'Internal: Worker process for GPU-isolated transcription Reads audio from stdin, writes transcription result to stdout'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "setup" -d 'Setup and installation utilities'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "doctor" -d 'Check that everything voxtype needs is installed and working'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "advise" -d 'Inspect effective settings and suggest configuration improvements'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "config" -d 'Show or modify configuration'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "info" -d 'Inspect runtime/install information'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "keys" -d 'Save, remove or check cloud engines\' API keys'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "osd" -d 'On-screen display utilities'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "configure" -d 'Open the interactive configuration TUI'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "settings" -d 'Open the graphical settings'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "status" -d 'Show daemon status (for Waybar/polybar integration)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "stats" -d 'Show dictation stats (words, WPM) parsed from the journal'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "record" -d 'Control recording from external sources (compositor keybindings, scripts)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "meeting" -d 'Meeting transcription mode'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "paste-last" -d 'Paste your last dictation again, into the focused window'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "cloud" -d 'Voxtype Cloud: start the free tier, check credentials and usage'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "history" -d 'Recover, search and manage dictation history'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "learn" -d 'Teach [text.replacements] from an edited dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "check-update" -d 'Check for updates'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and not __fish_seen_subcommand_from daemon transcribe dictate transcribe-worker setup doctor advise config info keys osd configure settings status stats record meeting paste-last cloud history learn check-update help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from dictate" -f -a "start" -d 'Start a zero-daemon recording (loads model while you speak, exits after delivery)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from dictate" -f -a "stop" -d 'Stop the active zero-daemon recording, transcribe, deliver text, and exit'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from dictate" -f -a "toggle" -d 'Toggle zero-daemon dictation (stop if recording, start otherwise)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from dictate" -f -a "cancel" -d 'Cancel the active zero-daemon recording without transcribing or delivering text'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from dictate" -f -a "status" -d 'Print zero-daemon dictation status ("recording" or "idle")'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "check" -d 'Check system configuration and dependencies (same report as `voxtype doctor`)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "systemd" -d 'Install voxtype as a systemd user service (Linux)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "icons" -d 'Install bundled Linux tray theme icons (embedded pixmaps work without this)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "waybar" -d 'Show Waybar configuration snippets'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "dms" -d 'DankMaterialShell (DMS) integration'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "omarchy" -d 'Link the packaged Voxtype panel into Omarchy'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "model" -d 'Interactive model selection and download'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "gpu" -d 'Manage GPU acceleration (unified Vulkan backend for Whisper, Parakeet, Cohere, and GGUF)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "remote" -d 'Use a hosted speech-to-text provider with your own API key'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "npu" -d 'Manage Intel NPU acceleration through OpenVINO'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "variant" -d '[Deprecated in 2.0] Single binary; check or clean up leftover 1.x variants'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "onnx" -d '[Deprecated in 2.0] Legacy alias; 2.0 is a single binary without ONNX Runtime'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "parakeet" -d '[Deprecated in 2.0] Hidden alias for \'onnx\' (backwards compatibility)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "compositor" -d 'Compositor integration (fixes modifier key interference)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "first-run" -d 'Choose how to transcribe on a machine with no model: download one or use the cloud'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "calibrate" -d 'Compare local models using your voice and microphone'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "migrate" -d 'Migrate 1.x models, profiles, and leftover multi-binary artifacts to 2.0'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "skill" -d 'Install the voxtype-setup skill for your coding agents'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "browser-extension" -d 'Connect the voxtype browser extension, which names meeting speakers'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "vad" -d 'Download the Silero VAD model for speech detection'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "lard" -d 'Download, install or inspect the optional English LARD disfluency model'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "punctuation" -d 'Download the optional punctuation/casing model'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "osd" -d 'Apply or list OSD recipe presets, or show which OSD frontend runs'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from setup" -f -a "quickshell" -d 'Install the Quickshell QML tree for the voxtype-osd-quickshell launcher'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from advise" -f -a "review" -d 'Preview the exact config changes a suggestion would make without writing'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from advise" -f -a "apply" -d 'Apply a suggestion to config.toml (preserves comments and saves undo state)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from advise" -f -a "dismiss" -d 'Dismiss or snooze a suggestion until its snooze expires or evidence changes'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from advise" -f -a "undo" -d 'Restore the previous configuration from the last applied suggestion'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from advise" -f -a "benchmark" -d 'Run an optional local benchmark for resident vs subprocess isolation'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "select-model" -d 'Switch to an installed model and its engine in one write, without downloading or restarting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "validate-selection" -d 'Check the active engine/model/backend and acceleration backend without loading audio'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "set" -d 'Set a single configuration value in the on-disk config file'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "unset" -d 'Remove a configuration value, restoring its built-in default'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "rename-profile" -d 'Rename a profile, keeping its settings and the profile modifier keys that name it'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "get" -d 'Print resolved configuration values'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from config" -f -a "schema" -d 'Describe every settable configuration key'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "variants" -d '[Deprecated in 2.0] Show single-binary status (2.0 removed 1.x multi-binary variants)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "devices" -d 'List audio capture devices'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "models" -d 'List downloadable models per engine and which are installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "accel" -d 'Report whether the running daemon is GPU-accelerated'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "engines" -d 'List transcription engines and which are compiled into this binary'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "presets" -d 'List the hosted provider presets for Whisper remote mode'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "recommend" -d 'Recommend the best local model for a language on this machine\'s hardware'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from info" -f -a "styles" -d 'List installed OSD styles (Quickshell frontend)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from keys" -f -a "set" -d 'Save a cloud engine\'s API key, read from standard input'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from keys" -f -a "remove" -d 'Remove the key file `keys set` wrote for an engine or preset'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from keys" -f -a "check" -d 'Test a provider or preset\'s API key with a short silent clip'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from keys" -f -a "status" -d 'Show where each cloud engine\'s API key comes from, never the key'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from osd" -f -a "preview" -d 'Show a sample of the on-screen display without recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from record" -f -a "start" -d 'Start recording (send SIGUSR1 to daemon)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from record" -f -a "stop" -d 'Stop recording and transcribe (send SIGUSR2 to daemon)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from record" -f -a "toggle" -d 'Toggle recording state'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from record" -f -a "cancel" -d 'Cancel current recording or transcription (discard without output)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "start" -d 'Start a new meeting transcription'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "stop" -d 'Stop the current meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "pause" -d 'Pause the current meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "resume" -d 'Resume a paused meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "status" -d 'Show meeting status'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "list" -d 'List past meetings'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "export" -d 'Export a meeting transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "share" -d 'Share a meeting\'s summary and notes, and optionally its transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "actions" -d 'List a meeting\'s action items, or send them to Todoist or as Omarchy reminders'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "show" -d 'Show meeting details'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "delete" -d 'Delete a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "recover" -d 'Finish or discard meetings the daemon never finished'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "calendar" -d 'Meeting titles from your calendar: the private iCal link'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "title" -d 'Give a meeting a new title'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "label" -d 'Label a speaker in a meeting transcript'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "suggest" -d 'Check for a call and say whether voxtype would offer to record it'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "reassign" -d 'Move one transcript line to another speaker'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "edit" -d 'Correct the text of one transcript line'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "delete-line" -d 'Hide one transcript line, or bring it back'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "announcement" -d 'Show the recording announcement\'s voice, or download the Jessica voice'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "notice" -d 'Show the recording-consent notice, or acknowledge it'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "notes" -d 'Read or write a meeting\'s notes'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "annotate" -d 'Attach a note or highlight to one transcript line'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "play" -d 'Play a meeting\'s kept audio from a line or a time'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "search" -d 'Search across meetings'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "my-name" -d 'Show the name meetings use for you, or a suggestion for it'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "waveform" -d 'Peak levels of a meeting\'s kept audio, for drawing a waveform'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "view" -d 'Open the live meeting view'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "import" -d 'Import a recording made elsewhere as a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "retranscribe" -d 'Transcribe a meeting again from its kept audio'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "summarize" -d 'Generate an AI summary of a meeting'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "ask" -d 'Ask a question about a meeting, during or after it'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "watch" -d 'Watch the meeting in the terminal'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "soundcheck" -d 'Check the meeting microphone and loopback levels without recording'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "speaker-host" -d 'Native messaging host for the voxtype browser extension (started by the browser, not by hand)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "assistant" -d 'Choose and allow the agent that answers questions and writes summaries'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from meeting" -f -a "todoist" -d 'Connect a Todoist account for `meeting actions --send todoist`'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from cloud" -f -a "trial" -d 'Start Voxtype Cloud\'s free tier on this computer'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from cloud" -f -a "status" -d 'Show the license key\'s source, the token and the device ID'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from cloud" -f -a "device-id" -d 'Print this computer\'s device ID and what it is made from'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from cloud" -f -a "plans" -d 'Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "view" -d 'Open the history window, or a terminal reader when no window is installed'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "list" -d 'List recent dictations, newest first (the default)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "search" -d 'Search dictations and meetings by their words'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "show" -d 'Show one dictation in full, with its automatic edits'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "copy" -d 'Copy a dictation\'s text to the clipboard (the most recent when no ID)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "paste" -d 'Send a dictation\'s text again through the normal output path'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "correct" -d 'Set your own correction of a dictation'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "delete" -d 'Delete one dictation from history and the search index'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "clear" -d 'Delete whole days of history'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "pause" -d 'Stop recording dictations until `voxtype history resume`'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "resume" -d 'Start recording dictations again after `voxtype history pause`'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "enable" -d 'Turn history on (sets history.enabled = true)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "disable" -d 'Turn history off (sets history.enabled = false); keeps what is stored'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "rule" -d 'Always type a misheard word or phrase your way (adds a text replacement)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "retention" -d 'Set how many days of history to keep (sets history.retention_days)'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "status" -d 'Whether history is on, paused, and how much it holds'
complete -c voxtype -n "__fish_voxtype_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "reindex" -d 'Rebuild the search index from the day files'
