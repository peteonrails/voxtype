# Fish completion for voxtype

# Disable file completion by default
complete -c voxtype -f

# Global options
complete -c voxtype -s c -l config -d 'Path to config file' -r -F
complete -c voxtype -s v -l verbose -d 'Increase verbosity'
complete -c voxtype -s q -l quiet -d 'Quiet mode (errors only)'
complete -c voxtype -l clipboard -d 'Force clipboard mode'
complete -c voxtype -l paste -d 'Force paste mode'
complete -c voxtype -l engine -d 'Override transcription engine' -xa 'whisper parakeet moonshine sensevoice paraformer dolphin omnilingual cohere soniox deepgram assemblyai xai elevenlabs voxtype-cloud'
complete -c voxtype -l model -d 'Override model' -xa 'tiny tiny.en base base.en small small.en medium medium.en large-v3 large-v3-turbo parakeet-tdt-0.6b-v3 parakeet-ultra-Q8_0.gguf cohere-transcribe-03-2026-Q8_0.gguf'
complete -c voxtype -l hotkey -d 'Override hotkey' -xa 'SCROLLLOCK PAUSE RIGHTALT F13 F14 F15 F16 F17 F18 F19 F20'
complete -c voxtype -s h -l help -d 'Print help'
complete -c voxtype -s V -l version -d 'Print version'

# Commands
complete -c voxtype -n __fish_use_subcommand -a daemon -d 'Run as background daemon'
complete -c voxtype -n __fish_use_subcommand -a transcribe -d 'Transcribe an audio file'
complete -c voxtype -n __fish_use_subcommand -a setup -d 'Check dependencies and download models'
complete -c voxtype -n __fish_use_subcommand -a doctor -d 'Run diagnostics'
complete -c voxtype -n __fish_use_subcommand -a config -d 'Inspect or modify configuration'
complete -c voxtype -n __fish_use_subcommand -a info -d 'Show devices, models, and binary variants'
complete -c voxtype -n __fish_use_subcommand -a keys -d 'Show key names for hotkey configuration'
complete -c voxtype -n __fish_use_subcommand -a osd -d 'On-screen display utilities'
complete -c voxtype -n __fish_use_subcommand -a configure -d 'Open interactive configuration TUI'
complete -c voxtype -n __fish_use_subcommand -a settings -d 'Open graphical settings window'
complete -c voxtype -n __fish_use_subcommand -a status -d 'Show daemon status'
complete -c voxtype -n __fish_use_subcommand -a record -d 'Control recording from external triggers'
complete -c voxtype -n __fish_use_subcommand -a meeting -d 'Record, transcribe, and manage meetings'
complete -c voxtype -n __fish_use_subcommand -a paste-last -d 'Paste the last dictation'
complete -c voxtype -n __fish_use_subcommand -a cloud -d 'Manage Voxtype Cloud account'
complete -c voxtype -n __fish_use_subcommand -a history -d 'Browse and search dictation history'
complete -c voxtype -n __fish_use_subcommand -a check-update -d 'Check for a newer release'
complete -c voxtype -n __fish_use_subcommand -a help -d 'Print help information'

# Subcommands
complete -c voxtype -n '__fish_seen_subcommand_from transcribe' -l engine -d 'Override engine' -xa 'whisper parakeet moonshine sensevoice paraformer dolphin omnilingual cohere soniox deepgram assemblyai xai elevenlabs voxtype-cloud'
complete -c voxtype -n '__fish_seen_subcommand_from transcribe' -F

complete -c voxtype -n '__fish_seen_subcommand_from setup' -a 'systemd waybar gpu onnx model dms omarchy quickshell osd macos app-bundle npu'
complete -c voxtype -n '__fish_seen_subcommand_from setup' -l download -d 'Download model'
complete -c voxtype -n '__fish_seen_subcommand_from setup' -l model -d 'Model to download'

complete -c voxtype -n '__fish_seen_subcommand_from record' -a 'start stop toggle cancel'
complete -c voxtype -n '__fish_seen_subcommand_from meeting' -a 'start stop pause resume status list show export summarize label import ask assistant actions play detect'
complete -c voxtype -n '__fish_seen_subcommand_from history' -a 'list show search clear delete'
complete -c voxtype -n '__fish_seen_subcommand_from config' -a 'show get set unset schema path'
complete -c voxtype -n '__fish_seen_subcommand_from info' -a 'devices models variants'
complete -c voxtype -n '__fish_seen_subcommand_from osd' -a 'preview'
complete -c voxtype -n '__fish_seen_subcommand_from cloud' -a 'login logout status'
complete -c voxtype -n '__fish_seen_subcommand_from status' -l format -l extended -l follow -l icon-theme
