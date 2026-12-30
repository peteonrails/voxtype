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

## Plans

| Plan | Status | What it covers |
|------|--------|----------------|
| **Free / Early Tester** | Available now | 160 min/mo (60 min/day) with no account via `voxtype cloud trial`, or an issued early-tester license key. |
| **Voxtype Cloud Pro** | Coming soon | Higher monthly limits, priority capacity, and hosted models for daily dictation and meetings. |
| **Voxtype Enterprise** | Coming soon | Team key management, higher volume, and dedicated or custom endpoints. |

Public billing and self-serve upgrades for **Voxtype Cloud Pro** and
**Voxtype Enterprise** are not open yet. If you have an issued early-tester
license key, configure it now using [Credentials](#credentials).

Run `voxtype cloud plans` (or `voxtype cloud plans --json`) to inspect the
plan lineup and key configuration paths from the CLI.

## The free tier

```bash
voxtype cloud trial            # asks first, then uses the cloud for dictation
voxtype cloud trial --bridge   # use the cloud only while a model downloads
systemctl --user restart voxtype
```

`voxtype cloud trial` starts the free tier. It needs no account and no key,
and nothing is charged. The free tier gives 160 minutes of audio a month,
about 20,000 words of dictation, and at most 60 minutes of audio per
computer in one day. Meetings transcribed through the cloud count against
the same minutes (see [Meetings](#meetings)). When the day's or the month's
minutes are used up, cloud dictation stops with a message saying when they
reset; your local model keeps working.

New free-tier signups are limited each day. When the day's signups are
taken, `voxtype cloud trial` says to try again tomorrow; computers that
already started the free tier are not affected.

Two models are available on the free tier:

| Model | `model =` | Languages |
|-------|-----------|-----------|
| Whisper large-v3-turbo (the default) | `whisper-large-v3-turbo` | about 100, detected automatically |
| GigaAM-v4 | `gigaam-v4` | English and Russian (short dictation up to 30 s) |

```bash
voxtype config set voxtype-cloud.model gigaam-v4
```

GigaAM-v4 is tuned for short push-to-talk dictation. Recordings longer than
30 seconds and meetings automatically steer to `whisper-large-v3-turbo` so
sentence punctuation stays intact.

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
- stable on this computer;
- impossible to turn back into the machine ID;
- free of any hostname, user name or hardware serial number.

It is sent only to Voxtype Cloud: when the free tier starts and when voxtype
renews its access token. The raw machine ID never leaves this computer.

The device ID is not a secret. `/etc/machine-id` is readable by every user
and app on the computer, and the voxtype key is public, so anything running
here can compute the same ID. Computers cloned from one image (a VM template
or a golden cloud image) share a machine ID, and so share one device ID and
one free-tier allowance, until each one's `/etc/machine-id` is reset.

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

A license key (including an early-tester key) can be set in any of these ways:

| Source | Example |
|--------|---------|
| Key helper (stdin, writes 0600 default file) | `voxtype keys set voxtype-cloud` |
| Environment | `VOXTYPE_CLOUD_LICENSE_KEY=...` |
| Key file | `[voxtype-cloud] license_key_file = "~/keys/cloud"` |
| systemd credential | `LoadCredential=voxtype-cloud-license-key:...` |

In the TUI (`voxtype settings`), pick **Voxtype Cloud** under **Cloud** and
press `e` to paste an issued license key without echoing it to the terminal.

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
# timeout_secs = 180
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
Meetings always use `whisper-large-v3-turbo`, even when dictation is set to
`gigaam-v4`.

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
voxtype cloud plans            # plan lineup (Free / Early Tester, Pro, Enterprise)
voxtype doctor                 # includes the cloud.* checks
```

`voxtype cloud status --json` prints the same as flat fields for scripts and
settings panels: `endpoint`, `device_id`, `license_key_source`,
`token_expires_at`, `token_valid`, `upload_format`, `ffmpeg`, `bridge`, and
with `--online` a `usage` object (`audio_seconds_used`,
`monthly_audio_seconds`, `remaining_audio_seconds`, `resets_at`). Each value
that could not be read is `null`, with the reason in the matching
`device_error`, `license_key_error` or `usage_error`.

## When the service is busy

Voxtype Cloud answers some requests with "busy" instead of a transcript,
and says how long to wait. Nothing is counted against your minutes when it
does. What each message means:

| Message | What it means | What to do |
|---------|---------------|------------|
| The Voxtype Cloud model is busy. Try again in 5 s | The model you chose is busy for a moment. Voxtype waits and tries once more on its own. | Usually nothing: the retry delivers the text. If it says so again, dictate again in a few seconds. |
| Voxtype Cloud is at capacity right now. Try again in 30 s | The service as a whole is at capacity. | Dictate again in about 30 seconds, or use a local model. |
| Voxtype Cloud is busy right now. Try again in N s | Too many requests reached the service in the last minute. | Dictate again after the time shown. |
| Voxtype Cloud has reached its capacity for today | The service's capacity for the day is used. | Use a local model; the cloud is back after the time shown. |
| Voxtype Cloud is still transcribing another recording from this computer | Two recordings from this computer were in flight at once. | Dictate again in a moment. |
| Today's Voxtype Cloud minutes are used up | This computer used the free tier's 60 minutes of audio for the day. | Use a local model until the time shown (midnight UTC, in your local time). |
| This month's Voxtype Cloud minutes are used up | The free tier's 160 minutes for the month are used. | Use a local model until the date shown. |
| Voxtype Cloud has reached today's limit for new free-tier signups | Today's signups are taken. | Run `voxtype cloud trial` again tomorrow. |

Voxtype waits up to 180 seconds for one request (`timeout_secs`), longer
than the service takes to finish or refuse one, so a slow answer is not cut
off. `VOXTYPE_CLOUD_TIMEOUT_SECS` and `--voxtype-cloud-timeout-secs` change
it for one run.

Voxtype does not switch to your local model by itself when the cloud is
busy: dictation keeps the setup you chose. Flip to the local one with
`voxtype config set dictation.source local` until the cloud is back.

## Troubleshooting

| Message | What to do |
|---------|------------|
| No Voxtype Cloud license key on this computer | `voxtype cloud trial` |
| ... can be read by other users | `chmod 600` the file named |
| Voxtype Cloud did not accept the license key | The key was revoked or replaced. Run `voxtype cloud trial` again; the computer keeps this month's usage. |
| This month's Voxtype Cloud minutes are used up | The free tier's 160 minutes are used. Use a local model until the date shown: `voxtype setup model` |
| Voxtype Cloud is not taking new free-tier signups right now | Signups are paused. Use a local model. |
| Today's Voxtype Cloud minutes are used up | The free tier's 60 minutes for the day are used. Use a local model until the time shown. |
| Voxtype Cloud is busy, at capacity, or the model is busy | See [When the service is busy](#when-the-service-is-busy). |
| Voxtype Cloud refused the request (400 model_not_allowed) | The free tier offers `whisper-large-v3-turbo` and `gigaam-v4`: `voxtype config set voxtype-cloud.model whisper-large-v3-turbo` |
| Cannot read a machine ID | `sudo systemd-machine-id-setup` |
| [voxtype-cloud] endpoint is ..., not Voxtype Cloud's https://api.voxtype.io | Remove `endpoint`, or set `allow_custom_endpoint = true` if you trust that server |
| Recordings are uploaded as WAV | Install `ffmpeg`, or set `upload_format = "wav"` |
