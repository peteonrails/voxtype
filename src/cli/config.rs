//! `voxtype config` subcommand actions.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum ConfigAction {
    /// Switch to an installed model and its engine in one write, without downloading or restarting
    #[command(long_about = "\
        Switch to an installed model and its engine in one write, without \
        downloading or restarting\n\n\
        Sets `engine` and `<ENGINE>.model` together, so a frontend can move \
        from one engine's model to another's in a single validated save. \
        Works for every engine `voxtype config set engine` accepts: whisper, \
        parakeet, moonshine, sensevoice, paraformer, dolphin, omnilingual, \
        cohere, gguf and openvino. The model must already be downloaded \
        (`voxtype info models` shows what is installed), and the engine must \
        be compiled into this binary.\n\n\
        Nothing is written when the selection is refused: the config file is \
        left byte-identical. Restart the daemon separately to apply it.\n\n\
        Exit codes: 0 on success, 2 for an unknown engine, an engine this \
        binary lacks, or a model that is missing or incompatible, 1 for \
        filesystem errors.\n\n\
        Examples:\n  \
        voxtype config select-model parakeet parakeet-ultra-Q8_0.gguf\n  \
        voxtype config select-model omnilingual omnilingual-300m\n  \
        voxtype config select-model whisper large-v3-turbo\n  \
        voxtype config select-model gguf Qwen3-ASR-0.6B-Q8_0.gguf --language en")]
    SelectModel {
        /// Engine to switch to, e.g. parakeet, whisper, moonshine, gguf
        engine: String,
        /// Installed model of that engine, as `voxtype info models` names it, or a model path
        model: String,
        /// Explicit GGUF language hint (engine gguf only); omitted preserves a compatible saved hint
        #[arg(long)]
        language: Option<String>,
        /// Make the model the local setup's without moving [dictation]
        /// source, so dictation keeps using the cloud when it is on Cloud
        #[arg(long)]
        keep_source: bool,
    },

    /// Check the active engine/model/backend and installed worker without loading audio
    ValidateSelection {
        /// Refuse while a running daemon is busy or its idle state cannot be verified
        #[arg(long)]
        require_idle: bool,
    },

    /// Set a single configuration value in the on-disk config file
    ///
    /// Comments and unrelated fields are preserved. Most keys need a daemon
    /// restart to take effect; the command says so when they do.
    // Deliberately no engine list here: `engine_names_csv()` enumerates every
    // TranscriptionEngine variant, including ones `config set engine` does
    // not accept. `voxtype info engines` reports what this binary can
    // actually switch to.
    #[command(long_about = "\
        Set a single configuration value in the on-disk config file\n\n\
        KEY is a dotted TOML path from the allowlist printed by \
        `voxtype config schema`; VALUE is type-checked and range-checked \
        against that key before anything is written. Comments and unrelated \
        fields are preserved.\n\n\
        Word replacements are addressed by their spoken form: \
        `text.replacements.<from>`. Segments may be quoted as in TOML, so \
        `text.replacements.\"vox type\"` and `text.replacements.vox type` \
        name the same entry; quote an entry that contains a dot.\n\n\
        Exit codes: 0 on success, 2 for an unknown key, an invalid value, or \
        a key belonging to an engine this binary wasn't built with, 1 for \
        filesystem and validation failures.\n\n\
        Examples:\n  \
        voxtype config set engine whisper\n  \
        voxtype config set hotkey.key F13\n  \
        voxtype config set audio.feedback.volume 0.6\n  \
        voxtype config set text.replacements.btw 'by the way'\n  \
        voxtype config set profiles.cs.engine whisper\n  \
        voxtype config set profiles.cs.language cs\n\n\
        Profiles are addressed as profiles.<name>.<field>, with the fields \
        `voxtype config schema --json` lists under profile_keys: engine \
        (local, cloud, an engine name or remote), model, language, streaming, \
        output_mode, post_process_command and post_process_timeout_ms. \
        Setting a field of a profile that does not exist creates it. Names \
        take letters, digits, - and _.\n\n\
        See `voxtype info engines` for the engines this binary supports.")]
    Set {
        /// Dotted config key, e.g. hotkey.mode or audio.feedback.volume
        #[arg(value_name = "KEY")]
        key: String,

        /// New value. Booleans accept true/false, 1/0, yes/no, on/off.
        /// Omit when passing `--stdin`.
        #[arg(
            value_name = "VALUE",
            required_unless_present = "stdin",
            conflicts_with = "stdin"
        )]
        value: Option<String>,

        /// Read the new value from stdin (trimmed) so secrets stay out of
        /// process arguments.
        #[arg(long)]
        stdin: bool,

        /// Print the outcome as JSON on stdout: key, value, path,
        /// restart_required, warning, changed. Errors stay on stderr with
        /// the same exit codes.
        #[arg(long)]
        json: bool,
    },

    /// Remove a configuration value, restoring its built-in default
    #[command(long_about = "\
        Remove a configuration value, restoring its built-in default\n\n\
        Removing a key that isn't present succeeds (exit 0) and says it was \
        not set, without touching the file. Use this rather than \
        setting an empty string — an empty value is rejected, because for \
        most keys it isn't the same thing as \"unset\".\n\n\
        Examples:\n  \
        voxtype config unset whisper.initial_prompt\n  \
        voxtype config unset text.replacements.btw\n  \
        voxtype config unset profiles.cs.language\n  \
        voxtype config unset profiles.cs          # removes the whole profile")]
    Unset {
        /// Dotted config key to remove
        #[arg(value_name = "KEY")]
        key: String,

        /// Print the outcome as JSON on stdout (the `config set --json` shape)
        #[arg(long)]
        json: bool,
    },

    /// Rename a profile, keeping its settings and the profile modifier keys that name it
    #[command(long_about = "\
        Rename a profile, keeping its settings\n\n\
        Moves [profiles.OLD] to [profiles.NEW] and points any \
        [hotkey.profile_modifiers] entry that names OLD at NEW. Compositor \
        bindings that pass --profile OLD are yours to update.\n\n\
        Exit codes: 0 on success, 2 when OLD does not exist, NEW already \
        exists, or a name holds anything but letters, digits, - and _.\n\n\
        Example:\n  \
        voxtype config rename-profile cs czech")]
    RenameProfile {
        /// Current profile name
        old: String,
        /// New profile name
        new: String,

        /// Print the outcome as JSON on stdout: {"old", "new", "path"}
        #[arg(long)]
        json: bool,
    },

    /// Print resolved configuration values
    #[command(long_about = "\
        Print resolved configuration values\n\n\
        With a KEY, prints that key's effective value (defaults applied). \
        Without one, prints every allowlisted key. Add --json for machine-\
        readable output; with a KEY that also reports the literal value \
        present in the config file, which is null when the key is absent and \
        the default is in play.\n\n\
        Examples:\n  \
        voxtype config get hotkey.mode\n  \
        voxtype config get audio.device --json\n  \
        voxtype config get --json\n  \
        voxtype config get profiles               # every profile, as JSON\n  \
        voxtype config get profiles.cs.engine")]
    Get {
        /// Dotted config key. Omit to print every allowlisted key.
        #[arg(value_name = "KEY")]
        key: Option<String>,

        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// Describe every settable configuration key
    ///
    /// Emits the key allowlist with types, valid values, current values, and
    /// which keys this binary can actually honor. Intended for building
    /// settings UIs against.
    Schema {
        /// Emit machine-readable JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },
}
