# Fire Speaker protocol (v1)

Fire Speaker uses standard RTP for audio and a small JSON-over-UDP control
channel. Any device that implements this page can act as a receiver or sender.

## Discovery

Receivers advertise `_firespeaker._udp` over mDNS/DNS-SD. The service port is
the **control port**. TXT records:

| Key        | Example            | Meaning                                  |
|------------|--------------------|------------------------------------------|
| `v`        | `1`                | Protocol version                         |
| `media`    | `5004`             | RTP port                                 |
| `codecs`   | `l16,opus`         | Supported codecs, in order of preference |
| `model`    | `Amazon AFTGAZL`   | Manufacturer and model                   |
| `platform` | `fireos`           | `fireos`, `googletv` or `androidtv`      |

Default ports: control `5005/udp`, media `5004/udp`.

## Media (RTP, RFC 3550)

| Codec | Payload type | Format                                 | Packet  |
|-------|--------------|----------------------------------------|---------|
| L16   | 96 (dynamic) | 48 kHz, stereo, 16-bit big-endian (RFC 3551) | 5 ms (240 frames, 960 bytes) |
| Opus  | 97 (dynamic) | 48 kHz stereo (RFC 7587)               | 10 ms   |

- The SSRC equals the control `session` id.
- The timestamp counts 48 kHz frames and keeps advancing while the sender is
  silent; the sequence number only advances for packets actually sent.
- Silence suppression: after 500 ms below -80 dBFS the sender stops sending.
  The first packet of the next talkspurt has the **marker bit** set; receivers
  must not count the gap as an underrun.
- Senders mark media packets with DSCP EF (46) so Wi-Fi WMM treats them as voice.

## Control (JSON over UDP)

One JSON object per datagram, sent to the control port. The receiver replies
to the datagram's source address. All messages after `hello` carry `session`
(an unsigned 32-bit id chosen by the sender).

### Sender → receiver

```json
{"type":"hello","v":1,"session":123,"sender":"my-pc"}
{"type":"format","session":123,"codec":"l16","rate":48000,"channels":2,
 "ptime_ms":5,"payload_type":96,"latency_ms":40}
{"type":"keepalive","session":123,"volume":0.42,"muted":false}
{"type":"volume","session":123,"volume":0.42,"muted":false}
{"type":"stop","session":123}
```

- `latency_ms` (optional, 20–150) is the jitter-buffer target; without it the
  receiver uses its own setting.
- `volume` is a linear gain (1.0 = 100 %) from the sender's output device;
  the receiver multiplies it with its own volume.
- Keepalives go out every second. **A receiver stops playback when it hears
  nothing for 3 seconds.**

### Receiver → sender

```json
{"type":"welcome","v":1,"session":123,"receiver":"Living Room Cube",
 "model":"Amazon AFTGAZL","platform":"fireos","codecs":["l16","opus"],"media_port":5004}
{"type":"format_ok","session":123}
{"type":"status","session":123,"format":true,"state":"playing","buffer_ms":41.2,
 "target_ms":40,"jitter_ms":1.3,"output_ms":97,"received":2000,"lost":0,"late":0,
 "underruns":0,"loss_pct":0,"drift_ppm":12}
{"type":"error","session":123,"message":"unknown session"}
{"type":"stop","session":123,"reason":"taken over by another sender"}
```

- `status` answers each `keepalive`. `format: false` means the receiver lost
  the stream format (for example after a restart) and the sender should resend it.
- `error` with `unknown session` means the receiver doesn't know this session;
  the sender should start again with `hello`.
- One sender plays at a time; a `hello` with a new session takes over and the
  previous sender gets `stop`.

### Sequence

```
sender                         receiver
  | hello ------------------------> |
  | <------------------------ welcome
  | format -----------------------> |
  | <---------------------- format_ok
  | RTP ==========================> |   (every 5 ms while not silent)
  | keepalive (1 s) --------------> |
  | <------------------------- status
  | stop -------------------------> |
```
