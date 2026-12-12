# Voxtype macOS Installation Guide

Voxtype is a push-to-talk voice-to-text tool. The macOS release packages use Whisper for local speech recognition.

## Requirements

- Apple Silicon or Intel with macOS 13 (Ventura) or later for the universal DMG
- Apple Silicon with macOS 14 (Sonoma) or later for the DMG with speaker separation
- Microphone access
- Input Monitoring permission (for global hotkey)

## Install Speaker Separation

Download `voxtype-<version>-macos-arm64-diarization.dmg` from the [release downloads](https://github.com/peteonrails/voxtype/releases/latest).
Open the DMG. Drag Voxtype into Applications. Open Voxtype to run the setup wizard.

Install FFmpeg. Put `ffmpeg` and `ffprobe` on your path. Run this command for a stereo recording with your microphone first and remote voices second.

```bash
/Applications/Voxtype.app/Contents/MacOS/voxtype-bin meeting import recording.wav \
  --channels mic,loopback --diarization hybrid
```

The first import with hybrid diarization downloads the ECAPA-TDNN speaker model (about 84 MB).
See [Importing a Recording](MEETING_MODE.md#importing-a-recording) for other channel orders.

## Installation via Homebrew (Recommended)

```bash
# Add the tap
brew tap peteonrails/voxtype

# Install
brew install --cask peteonrails/voxtype/voxtype
```

The Cask installs a single `voxtype` command-line tool into your Homebrew
prefix and clears the quarantine flag on it. There is no app bundle, no
`/Applications` entry, and no login item: start the daemon yourself, or install
the formula instead of the cask if you want a `brew services` job.

The fastest way through the rest of setup is the TUI:

```bash
voxtype configure
```

### First-Time Security Setup

On first use, grant the permissions for dictation.

1. **Grant Input Monitoring permission (required for the hotkey):**
   - Open **System Settings** > **Privacy & Security** > **Input Monitoring**
   - Add and enable the terminal you run `voxtype` from

2. **Grant Microphone access** when macOS prompts on the first recording.

3. **Restart the daemon** to pick up permissions:
   ```bash
   pkill voxtype
   voxtype daemon
   ```

### Download a Speech Model

```bash
voxtype setup --download --model base.en
```

## Usage

Hold **Right Option** (⌥) to record, release to transcribe. Text is typed into the active application.

### Quick Commands

```bash
voxtype status              # Check daemon status
voxtype record start        # Start recording manually
voxtype record stop         # Stop and transcribe
voxtype doctor              # Verify setup, with fixes
voxtype menubar             # Show menu bar status icon
```

### Menu Bar Icon (Optional)

For a status icon showing recording state:

```bash
voxtype menubar
```

This shows:
- 🎙️ Ready (idle)
- 🔴 Recording
- ⏳ Transcribing

## Configuration

Config file: `~/.config/voxtype/config.toml`, honoring `$XDG_CONFIG_HOME` if set.

Older installs that wrote to `~/Library/Application Support/voxtype/config.toml`
keep using it until you move the file to `~/.config/voxtype/`.

```toml
# Transcription engine
engine = "whisper"

[hotkey]
key = "RIGHTALT"     # Right Option key
mode = "push_to_talk"  # or "toggle"

[whisper]
model = "base.en"

[output]
mode = "type"  # or "clipboard", "paste"
```

See [CONFIGURATION.md](CONFIGURATION.md) for full options.

## Troubleshooting

### Hotkey not working

1. Verify Input Monitoring permission is granted:
   - System Settings > Privacy & Security > Input Monitoring
   - Voxtype must be enabled

2. Restart the daemon:
   ```bash
   launchctl stop io.voxtype.daemon
   launchctl start io.voxtype.daemon
   ```

3. Check daemon logs:
   ```bash
   tail -f ~/Library/Logs/voxtype/stdout.log
   ```

### "Voxtype was blocked" / "damaged app"

If macOS blocks a build without Developer ID signing, open System Settings > Privacy & Security. Click "Open Anyway" if macOS shows it.

### Model not found

```bash
voxtype setup --download --model base.en
```

### Daemon not starting

```bash
# Check status
launchctl list | grep voxtype

# View logs
tail -f ~/Library/Logs/voxtype/stderr.log

# Manual start for debugging
voxtype daemon
```

### "Another instance is already running"

```bash
# Clean up stale state
pkill -9 voxtype
rm -rf /tmp/voxtype
launchctl start io.voxtype.daemon
```

## Uninstalling

```bash
brew uninstall --cask voxtype
```

This removes the `voxtype` command-line tool and the staged DMG payload.

To also remove data:
```bash
rm -rf ~/Library/Application\ Support/voxtype
rm -rf ~/Library/Logs/voxtype
```

## Building from Source

```bash
git clone https://github.com/peteonrails/voxtype.git
cd voxtype
cargo build --release --features parakeet
```

## Getting Help

- GitHub Issues: https://github.com/peteonrails/voxtype/issues
- Documentation: https://voxtype.io
