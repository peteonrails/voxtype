_voxtype() {
    local cur prev words cword
    _init_completion || return

    local commands="daemon transcribe setup doctor config info keys osd configure settings status record meeting paste-last cloud history check-update help"
    local global_opts="-c --config -v --verbose -q --quiet --clipboard --paste --model --hotkey --engine -h --help -V --version"

    case $prev in
        -c|--config)
            _filedir toml
            return
            ;;
        --model)
            COMPREPLY=($(compgen -W "tiny tiny.en base base.en small small.en medium medium.en large-v3 large-v3-turbo parakeet-tdt-0.6b-v3 parakeet-ultra-Q8_0.gguf cohere-transcribe-03-2026-Q8_0.gguf" -- "$cur"))
            return
            ;;
        --engine)
            COMPREPLY=($(compgen -W "whisper parakeet moonshine sensevoice paraformer dolphin omnilingual cohere soniox deepgram assemblyai xai elevenlabs voxtype-cloud" -- "$cur"))
            return
            ;;
        --hotkey)
            COMPREPLY=($(compgen -W "SCROLLLOCK PAUSE RIGHTALT F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24" -- "$cur"))
            return
            ;;
        transcribe)
            _filedir '@(wav|mp3|flac|ogg|m4a)'
            return
            ;;
    esac

    case ${words[1]} in
        daemon)
            COMPREPLY=($(compgen -W "$global_opts" -- "$cur"))
            return
            ;;
        transcribe)
            if [[ $cur == -* ]]; then
                COMPREPLY=($(compgen -W "--engine --model -h --help" -- "$cur"))
            else
                _filedir '@(wav|mp3|flac|ogg|m4a)'
            fi
            return
            ;;
        setup)
            COMPREPLY=($(compgen -W "systemd waybar gpu onnx model dms omarchy quickshell osd macos app-bundle npu --download --model --quiet --no-post-install -h --help" -- "$cur"))
            return
            ;;
        record)
            COMPREPLY=($(compgen -W "start stop toggle cancel -h --help" -- "$cur"))
            return
            ;;
        meeting)
            COMPREPLY=($(compgen -W "start stop pause resume status list show export summarize label import ask assistant actions play detect -h --help" -- "$cur"))
            return
            ;;
        history)
            COMPREPLY=($(compgen -W "list show search clear delete -h --help" -- "$cur"))
            return
            ;;
        config)
            COMPREPLY=($(compgen -W "show get set unset schema path -h --help" -- "$cur"))
            return
            ;;
        info)
            COMPREPLY=($(compgen -W "devices models variants -h --help" -- "$cur"))
            return
            ;;
        osd)
            COMPREPLY=($(compgen -W "preview -h --help" -- "$cur"))
            return
            ;;
        cloud)
            COMPREPLY=($(compgen -W "login logout status -h --help" -- "$cur"))
            return
            ;;
        status)
            COMPREPLY=($(compgen -W "--format --extended --follow --icon-theme -h --help" -- "$cur"))
            return
            ;;
        doctor|keys|configure|settings|paste-last|check-update)
            COMPREPLY=($(compgen -W "-h --help" -- "$cur"))
            return
            ;;
    esac

    if [[ $cur == -* ]]; then
        COMPREPLY=($(compgen -W "$global_opts" -- "$cur"))
    else
        COMPREPLY=($(compgen -W "$commands" -- "$cur"))
    fi
}

complete -F _voxtype voxtype
