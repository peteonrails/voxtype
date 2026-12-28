#compdef voxtype

_voxtype() {
    local -a commands
    commands=(
        'daemon:Run as background daemon'
        'transcribe:Transcribe an audio file'
        'setup:Check dependencies and download models'
        'doctor:Run diagnostics'
        'config:Inspect or modify configuration'
        'info:Show devices, models, and binary variants'
        'keys:Show key names for hotkey configuration'
        'osd:On-screen display utilities'
        'configure:Open interactive configuration TUI'
        'settings:Open graphical settings window'
        'status:Show daemon status'
        'record:Control recording from external triggers'
        'meeting:Record, transcribe, and manage meetings'
        'paste-last:Paste the last dictation'
        'cloud:Manage Voxtype Cloud account'
        'history:Browse and search dictation history'
        'check-update:Check for a newer release'
        'help:Print help information'
    )

    local -a global_opts
    global_opts=(
        '(-c --config)'{-c,--config}'[Path to config file]:config file:_files -g "*.toml"'
        '(-v --verbose)'{-v,--verbose}'[Increase verbosity (-v, -vv)]'
        '(-q --quiet)'{-q,--quiet}'[Quiet mode (errors only)]'
        '--clipboard[Force clipboard mode]'
        '--paste[Force paste mode]'
        '--engine[Override transcription engine]:engine:(whisper parakeet moonshine sensevoice paraformer dolphin omnilingual cohere soniox deepgram assemblyai xai elevenlabs voxtype-cloud)'
        '--model[Override model]:model:(tiny tiny.en base base.en small small.en medium medium.en large-v3 large-v3-turbo parakeet-tdt-0.6b-v3 parakeet-ultra-Q8_0.gguf cohere-transcribe-03-2026-Q8_0.gguf)'
        '--hotkey[Override hotkey]:key:(SCROLLLOCK PAUSE RIGHTALT F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24)'
        '(-h --help)'{-h,--help}'[Print help]'
        '(-V --version)'{-V,--version}'[Print version]'
    )

    _arguments -C \
        $global_opts \
        '1:command:->command' \
        '*::arg:->args'

    case $state in
        command)
            _describe -t commands 'voxtype command' commands
            ;;
        args)
            case $words[1] in
                transcribe)
                    _arguments \
                        '--engine[Override transcription engine]:engine:(whisper parakeet moonshine sensevoice paraformer dolphin omnilingual cohere soniox deepgram assemblyai xai elevenlabs voxtype-cloud)' \
                        '(-h --help)'{-h,--help}'[Print help]' \
                        '*:audio file:_files -g "*.wav *.mp3 *.flac *.ogg *.m4a"'
                    ;;
                setup)
                    _arguments \
                        '1:action:(systemd waybar gpu onnx model dms omarchy quickshell osd macos app-bundle npu)' \
                        '--download[Download model]' \
                        '--model[Model to download]:model:(tiny tiny.en base base.en small small.en medium medium.en large-v3 large-v3-turbo parakeet-tdt-0.6b-v3)' \
                        '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                record)
                    _arguments '1:action:(start stop toggle cancel)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                meeting)
                    _arguments '1:action:(start stop pause resume status list show export summarize label import ask assistant actions play detect)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                history)
                    _arguments '1:action:(list show search clear delete)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                config)
                    _arguments '1:action:(show get set unset schema path)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                info)
                    _arguments '1:action:(devices models variants)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                osd)
                    _arguments '1:action:(preview)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                cloud)
                    _arguments '1:action:(login logout status)' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                status)
                    _arguments '--format[Output format]:format:(text json)' '--extended[Extended JSON]' '--follow[Follow state changes]' '(-h --help)'{-h,--help}'[Print help]'
                    ;;
                daemon|doctor|keys|configure|settings|paste-last|check-update)
                    _arguments '(-h --help)'{-h,--help}'[Print help]'
                    ;;
            esac
            ;;
    esac
}

_voxtype "$@"
