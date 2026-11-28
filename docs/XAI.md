# xAI Grok Speech-to-Text

Voxtype can transcribe with xAI's Grok speech-to-text API, using your own xAI API key. It is a batch engine: when you stop recording, Voxtype sends the finished recording to `POST https://api.x.ai/v1/stt` in one request and types the transcript. There are no live partials while you speak.

The engine ships in every Voxtype binary and runs no model locally. It is never selected unless you choose it.

## Privacy

Audio is sent to xAI over TLS and processed on xAI's servers. **Use a local engine (Whisper, Parakeet) instead if your dictation contains anything you cannot send off-device.** Voxtype does not log the key or the audio.

## Setup

1. Create an API key in the xAI console.
2. Store it where only you can read it, and point Voxtype at it:

```bash
install -m 600 /dev/null ~/.config/voxtype/xai.key
$EDITOR ~/.config/voxtype/xai.key        # paste the key, save
voxtype config set xai.api_key_file "~/.config/voxtype/xai.key"
voxtype config set engine xai
voxtype doctor
systemctl --user restart voxtype
```

Instead of a key file you can set `XAI_API_KEY` (or `VOXTYPE_XAI_API_KEY`) in the daemon's environment. The environment wins over the file. The systemd user service does not see variables exported in your shell, which is why a key file is the simpler choice there.

The key never goes in `config.toml`. An `api_key` line in `[xai]` is ignored.

## Configuration

```toml
engine = "xai"

[xai]
api_key_file = "~/.config/voxtype/xai.key"
# language = "en"     # unset or "auto" detects the language
# format = true       # numbers and dates as written; needs a language
# timeout_secs = 120
# endpoint = "https://api.x.ai/v1/stt"
```

See [CONFIGURATION.md](CONFIGURATION.md#xai) for every option, its CLI flag and environment variable.

## Language and formatting

With a `language`, Voxtype sends it and, when `format = true`, asks xAI to write numbers, dates and the like the way they are read. xAI refuses `format` without a language, so with automatic detection Voxtype sends neither. `--language` and `VOXTYPE_LANGUAGE` set `xai.language` like they set other engines' language.

## Request

Voxtype encodes the 16 kHz mono recording as 16-bit PCM WAV and sends one multipart request with an `Authorization: Bearer` header. The optional `language` and `format` fields come first and the `file` part last, which xAI requires. The response's `text` is the transcript. A recording with no words gives an empty transcript, and nothing is typed. Voxtype does not retry a failed request, so a repeated hotkey press cannot duplicate text.

See [xAI Backend Issues](TROUBLESHOOTING.md#xai-backend-issues) for errors.

## Tests

Voxtype's tests run the engine against a local mock server. They never call xAI and need no key.
