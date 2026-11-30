# Voxtype Cloud

Voxtype Cloud transcribes your dictation on a hosted service instead of on
this computer, so you can dictate before (or without) downloading a model.
Audio leaves your machine when you use it, and the service keeps none of it.
It is never on by default, and voxtype tells you each time dictation moves
between the cloud and your local model.

Use it in one of two ways:

- **As your engine** (`engine = "voxtype-cloud"`): every dictation goes to
  the cloud. Nothing has to be downloaded.
- **As a bridge** (`[voxtype-cloud] bridge = true`): while your local model
  is still downloading, dictation goes to the cloud. When the model is on
  disk, voxtype switches to it and says so. From then on dictation stays on
  this computer.

## The free tier

```bash
voxtype cloud trial            # asks first, then uses the cloud for dictation
voxtype cloud trial --bridge   # use the cloud only while a model downloads
systemctl --user restart voxtype
```

`voxtype cloud trial` starts the free tier. It needs no account and no key,
and nothing is charged. The free tier gives 160 minutes of audio a month,
about 20,000 words of dictation. Meetings transcribed through the cloud
count against the same minutes (see [Meetings](#meetings)). When the month's
minutes are used up, cloud dictation stops with a message saying when they
reset; your local model keeps working.

Two models are available on the free tier:

| Model | `model =` | Languages |
|-------|-----------|-----------|
| Whisper large-v3-turbo (the default) | `whisper-large-v3-turbo` | about 100, detected automatically |
| GigaAM-v4 | `gigaam-v4` | English and Russian |

```bash
voxtype config set voxtype-cloud.model gigaam-v4
```

`voxtype cloud status --online` shows the minutes used and left this month.

### Your audio

Audio you dictate through the cloud is sent to Voxtype Cloud over HTTPS,
transcribed, and discarded. Voxtype Cloud keeps no recordings and no
transcripts. It keeps how many seconds of audio each device sent this month,
which is what the monthly minutes are counted from.

### The device ID

The free tier is tied to this computer by a device ID, so one computer gets
one allowance. The device ID is:

- an HMAC-SHA256 of this machine's ID (`/etc/machine-id`) under a fixed
  voxtype key, the same idea as systemd's app-specific machine IDs;
- stable on this computer, and different from the ID any other application
  derives;
- impossible to turn back into the machine ID;
- free of any hostname, user name or hardware serial number.

It is sent only to Voxtype Cloud: when the free tier starts and when voxtype
renews its access token. The raw machine ID never leaves this computer.

```bash
voxtype cloud device-id        # print it, with this explanation
```

Resetting `/etc/machine-id` gives a computer a new device ID.

## Credentials

`voxtype cloud trial` saves a license key to `~/.config/voxtype/keys/voxtype-cloud`
with mode 0600. Voxtype trades it for an access token that lasts about 15
minutes, cached in `$XDG_RUNTIME_DIR/voxtype/cloud/voxtype-cloud-token.json`
(also 0600, in a directory voxtype creates 0700), and renews the token
shortly before it expires or when the service rejects it. Without
`XDG_RUNTIME_DIR` (under `sudo`, cron or some ssh sessions) the token goes
to `~/.cache/voxtype/cloud/` instead, never the shared `/tmp`; with no home
directory either, it is kept in memory only. Recordings carry only the
token; the license key is sent only to renew it.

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
# allow_custom_endpoint = false  # needed for any other endpoint
# model = "whisper-large-v3-turbo"  # or "gigaam-v4" (English and Russian)
# language = "auto"           # or an ISO 639-1 code such as "de"
# upload_format = "opus"      # "opus" (needs ffmpeg) or "wav"
# timeout_secs = 60
```

Every key can be set with `voxtype config set voxtype-cloud.<key> <value>`.
`VOXTYPE_CLOUD_ENDPOINT`, `VOXTYPE_CLOUD_MODEL` and `VOXTYPE_CLOUD_LANGUAGE`
override `endpoint`, `model` and `language` without editing the file.

Recordings are uploaded as Ogg-Opus, about a tenth the size of WAV, when
`ffmpeg` is installed, and as WAV otherwise.

With `[dictation] source = "cloud"`, pick it as the cloud setup:

```bash
voxtype config set dictation.cloud_engine voxtype-cloud
```

### Another endpoint

Your license key goes only to `https://api.voxtype.io`. An `endpoint` that
points anywhere else would receive the key, so voxtype refuses it, with a
message saying why, unless you also allow it:

```toml
[voxtype-cloud]
endpoint = "https://cloud.example.com"
allow_custom_endpoint = true
```

or `VOXTYPE_CLOUD_ALLOW_CUSTOM_ENDPOINT=1`, or the daemon flag
`--voxtype-cloud-allow-custom-endpoint`. Only do this for a server you
trust. `voxtype doctor` and the daemon log warn while it is on. Any endpoint
must use HTTPS; plain HTTP is accepted only on localhost.

## Meetings

Meetings use Voxtype Cloud only when the meeting's engine is
`voxtype-cloud`. The download bridge never sends meeting audio to the cloud.

A meeting transcribed through the cloud counts against the free tier's
monthly minutes. Voxtype sends only the speech: before each chunk of a
meeting is uploaded, the silence between what was said is taken out, on
each audio source separately, so a 30-minute meeting counts close to its
spoken time rather than 30 minutes per source. Transcript timestamps still
show when each line was said.

## Checking it

```bash
voxtype cloud status           # key source, cached token, device, upload format
voxtype cloud status --online  # also this month's usage
voxtype doctor                 # includes the cloud.* checks
```

`voxtype cloud status --json` prints the same as flat fields for scripts and
settings panels: `endpoint`, `device_id`, `license_key_source`,
`token_expires_at`, `token_valid`, `upload_format`, `ffmpeg`, `bridge`, and
with `--online` a `usage` object (`audio_seconds_used`,
`monthly_audio_seconds`, `remaining_audio_seconds`, `resets_at`). Each value
that could not be read is `null`, with the reason in the matching
`device_error`, `license_key_error` or `usage_error`.

## Troubleshooting

| Message | What to do |
|---------|------------|
| No Voxtype Cloud license key on this computer | `voxtype cloud trial` |
| ... can be read by other users | `chmod 600` the file named |
| Voxtype Cloud did not accept the license key | The key was revoked or replaced. Run `voxtype cloud trial` again; the computer keeps this month's usage. |
| This month's Voxtype Cloud minutes are used up | The free tier's 160 minutes are used. Use a local model until the date shown: `voxtype setup model` |
| Voxtype Cloud is not taking new free-tier signups right now | Signups are paused. Use a local model. |
| Voxtype Cloud refused the request (400 model_not_allowed) | The free tier offers `whisper-large-v3-turbo` and `gigaam-v4`: `voxtype config set voxtype-cloud.model whisper-large-v3-turbo` |
| Cannot read a machine ID | `sudo systemd-machine-id-setup` |
| [voxtype-cloud] endpoint is ..., not Voxtype Cloud's https://api.voxtype.io | Remove `endpoint`, or set `allow_custom_endpoint = true` if you trust that server |
| Recordings are uploaded as WAV | Install `ffmpeg`, or set `upload_format = "wav"` |
