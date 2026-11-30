# Voxtype Cloud

Voxtype Cloud transcribes your dictation on a hosted service instead of on
this computer. Audio leaves your machine when you use it. It is never on by
default, and voxtype tells you each time dictation moves between the cloud
and your local model.

Use it in one of two ways:

- **As your engine** (`engine = "voxtype-cloud"`): every dictation goes to
  the cloud. Nothing has to be downloaded.
- **As a bridge** (`[voxtype-cloud] bridge = true`): while your local model
  is still downloading, dictation goes to the cloud. When the model is on
  disk, voxtype switches to it and says so. From then on dictation stays on
  this computer.

## The free trial

```bash
voxtype cloud trial            # asks first, then uses the cloud for dictation
voxtype cloud trial --bridge   # use the cloud only while a model downloads
systemctl --user restart voxtype
```

The trial needs no account and no key. It gives about 75 minutes of
dictation a month with the `whisper-large-v3-turbo` model. When the month's
allowance is used up, dictation stops with a message saying when it resets;
nothing is charged.

### The device ID

The trial is tied to this computer by a device ID, so one computer gets one
trial. The device ID is:

- an HMAC-SHA256 of this machine's ID (`/etc/machine-id`) under a fixed
  voxtype key, the same idea as systemd's app-specific machine IDs;
- stable on this computer, and different from the ID any other application
  derives;
- impossible to turn back into the machine ID;
- free of any hostname, user name or hardware serial number.

It is sent only to Voxtype Cloud: when the trial starts and when voxtype
renews its access token. The raw machine ID never leaves this computer.

```bash
voxtype cloud device-id        # print it, with this explanation
```

Resetting `/etc/machine-id` gives a computer a new device ID.

## Credentials

The trial saves a license key to `~/.config/voxtype/keys/voxtype-cloud`
with mode 0600. Voxtype trades it for an access token that lasts about 15
minutes, cached in `$XDG_RUNTIME_DIR/voxtype/voxtype-cloud-token.json`
(also 0600), and renews the token shortly before it expires or when the
service rejects it. Recordings carry only the token; the license key is
sent only to renew it.

Voxtype refuses to read either file if another user owns it or could read
it. `voxtype doctor` says which file and gives the `chmod 600` that fixes it.

A license key can also come from:

| Source | Example |
|--------|---------|
| Environment | `VOXTYPE_CLOUD_LICENSE_KEY=...` |
| Key file | `[voxtype-cloud] license_key_file = "~/keys/cloud"` |
| systemd credential | `LoadCredential=voxtype-cloud-license-key:...` |

## Configuration

```toml
[voxtype-cloud]
# bridge = false              # cloud only while the local model downloads
# license_key_file = "..."    # default: ~/.config/voxtype/keys/voxtype-cloud
# endpoint = "https://api.voxtype.io"
# model = "whisper-large-v3-turbo"
# language = "auto"           # or an ISO 639-1 code such as "de"
# upload_format = "opus"      # "opus" (needs ffmpeg) or "wav"
# timeout_secs = 60
```

Every key can be set with `voxtype config set voxtype-cloud.<key> <value>`.

Recordings are uploaded as Ogg-Opus, about a tenth the size of WAV, when
`ffmpeg` is installed, and as WAV otherwise.

## Checking it

```bash
voxtype cloud status           # key source, cached token, device, upload format
voxtype cloud status --online  # also this month's usage
voxtype doctor                 # includes the cloud.* checks
```

## Troubleshooting

| Message | What to do |
|---------|------------|
| No Voxtype Cloud license key on this computer | `voxtype cloud trial` |
| ... can be read by other users | `chmod 600` the file named |
| Voxtype Cloud did not accept the license key | The key was revoked or replaced. Run `voxtype cloud trial` again; a trial computer keeps its usage. |
| This month's Voxtype Cloud allowance is used up | Use a local model until the date shown: `voxtype setup model` |
| Voxtype Cloud's free trial is not open right now | Trials are paused. Use a local model. |
| Cannot read a machine ID | `sudo systemd-machine-id-setup` |
| Recordings are uploaded as WAV | Install `ffmpeg`, or set `upload_format = "wav"` |
