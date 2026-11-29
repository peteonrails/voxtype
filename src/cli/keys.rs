//! `voxtype keys` subcommand actions.

use clap::Subcommand;

#[derive(Subcommand)]
pub enum KeysAction {
    /// Save a cloud engine's API key, read from standard input
    #[command(long_about = "\
        Save a cloud engine's API key, read from standard input\n\n\
        The key is read from stdin, never from the command line, so it does \
        not land in shell history or the process list. Surrounding \
        whitespace is trimmed. It is written to \
        $XDG_CONFIG_HOME/voxtype/keys/<ENGINE> (~/.config/voxtype/keys/<ENGINE>) \
        with mode 0600, in a 0700 directory, replacing the file in one step.\n\n\
        That file is the last place the engine looks. An environment \
        variable, the engine's api_key_file or a systemd credential win \
        over it; the command says so when one is set. The daemon reads the \
        key when it next builds the engine.\n\n\
        Exit codes: 0 when saved, 2 for an engine that takes no key file or \
        an empty or malformed key, 1 for filesystem errors.\n\n\
        Examples:\n  \
        printf '%s' \"$KEY\" | voxtype keys set deepgram\n  \
        voxtype keys set elevenlabs < ~/Downloads/key.txt")]
    Set {
        /// Engine whose key to save (`voxtype keys status` lists them)
        engine: String,
    },

    /// Remove the key file `keys set` wrote for an engine
    Remove {
        /// Engine whose key file to remove
        engine: String,
    },

    /// Show where each cloud engine's API key comes from, never the key
    #[command(long_about = "\
        Show where each cloud engine's API key comes from, never the key\n\n\
        For every engine that reads an API key: whether a usable key was \
        found, where the one that wins comes from (env, key_file, \
        credential or default), the file `keys set` writes, and what wins \
        over that file while it is set.\n\n\
        --json prints an array of {id, provider, ready, source, from, \
        default_file, overrides_default_file, problem}.")]
    Status {
        /// One engine only
        engine: Option<String>,
        /// Machine-readable output
        #[arg(long)]
        json: bool,
    },
}
