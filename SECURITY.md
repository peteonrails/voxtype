# Security Policy

## Supported Versions

| Version | Supported          |
| ------- | ------------------ |
| 0.4.x   | :white_check_mark: |
| < 0.4   | :x:                |

## Reporting a Vulnerability

If you discover a security vulnerability in Voxtype, please report it responsibly:

1. **Do not** open a public GitHub issue for security vulnerabilities
2. Email the maintainer directly (see GitHub profile for contact info)
3. Include a detailed description of the vulnerability
4. If possible, include steps to reproduce

## What to Expect

- Acknowledgment of your report within 48 hours
- Regular updates on the progress of addressing the vulnerability
- Credit in the security advisory (unless you prefer to remain anonymous)

## Verifying a Release

Linux release files are signed twice.

`SHA256SUMS.txt` lists the binaries and tarballs. The `.deb` and `.rpm` are not in it, so they carry their own signatures.

### GPG

CI signs with the Voxtype Release Signing key:

```
9CCF7915B750CAE8B095ED1AA3FC9F33FD209279
```

To check a download:

```bash
gpg --keyserver keys.openpgp.org --recv-keys 9CCF7915B750CAE8B095ED1AA3FC9F33FD209279
gh release download v1.3.2 -R peteonrails/voxtype -p 'SHA256SUMS.txt*'
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
sha256sum -c --ignore-missing SHA256SUMS.txt
```

### Post-quantum

The second signature is [ML-DSA-44](https://csrc.nist.gov/pubs/fips/204/final) paired with Ed25519, made with [OpenSSH](https://www.openssh.com/). Both halves have to verify.

Why a second one? The GPG key is Ed25519, and a large enough quantum computer breaks Ed25519. Nobody has shown one. But a release signature has to hold up for as long as people install that release, and the second signature costs me one command.

You need OpenSSH 10.6 or newer:

```bash
gh release download v1.3.2 -R peteonrails/voxtype -p 'SHA256SUMS.txt*'
curl -fsSLO https://raw.githubusercontent.com/peteonrails/voxtype/main/allowed_signers
ssh-keygen -Y verify -f allowed_signers -I pete@peteonrails.com -n file \
  -s SHA256SUMS.txt.sshsig < SHA256SUMS.txt
```

The key fingerprint:

```
SHA256:KJwiMNXGdjW8KT/pEQGWnXbHqSDkI+ZGEwmwTbsgttM
```

Two caveats.

`allowed_signers` lives in this repository, next to the thing it vouches for. That is trust on first use. Compare the fingerprint with a copy you got some other way if that matters to you.

This key never touches CI. I sign on my own machine after the GPG signature checks out, so the `.sshsig` files can land a little after the release does.

## Security Considerations

### Recommended: Compositor Keybindings (No Special Permissions)

The preferred way to use voxtype is with **compositor keybindings** (Hyprland, Sway, River, etc.). This approach:

- Requires **no special permissions** or group membership
- Uses your compositor's native keybinding system
- Is more secure than the alternative

Configure your compositor to call `voxtype record start/stop/toggle`, and set `[hotkey] enabled = false` in your voxtype config. See the [User Manual](docs/USER_MANUAL.md#compositor-keybindings) for setup instructions.

### Alternative: Built-in Hotkey (Requires `input` Group)

If your desktop doesn't support key release events (GNOME, KDE, X11), voxtype can use its built-in evdev hotkey detection. This requires:

- **input group membership**: Grants read access to `/dev/input/event*` devices

**Security warning:** The `input` group grants access to **all keyboard input system-wide**. Any application running as your user with this permission can act as a keylogger. Only use this approach if compositor keybindings aren't available for your desktop.

### Text Injection

For text output, voxtype uses (in order of preference):
- **wtype**: Wayland-native, no special permissions
- **ydotool**: Requires the ydotoold daemon running
- **clipboard**: Falls back to copying text (user must paste)

## Scope

Security issues we care about:
- Vulnerabilities in Voxtype's code
- Unsafe handling of audio data or transcriptions
- Privilege escalation beyond documented requirements
- Dependencies with known vulnerabilities

Out of scope:
- Whisper model accuracy or transcription errors
- Third-party tools (ydotool, whisper.cpp) - report those upstream
