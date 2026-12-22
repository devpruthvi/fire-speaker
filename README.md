# Fire Speaker

Use an Amazon Fire TV (tested on the Fire TV Cube, 3rd gen) as a network speaker
for your computer. It shows up as an ordinary output device ("Fire Speaker").

- `sender/`: Rust sender. Captures audio and streams it over RTP.
- `receiver/`: Android TV / Fire OS receiver app (Kotlin).

Work in progress. Full documentation will be added as the features land.

## Usage

Start the Fire Speaker app on the TV, then on the computer:

```sh
fire-speaker stream          # find the receiver and stream to it
fire-speaker list            # show the receivers on the network
```

There is nothing to configure when both are on the same network. The receiver
advertises itself over mDNS (`_firespeaker._udp`) and the sender finds it:

- it picks the receiver it used last time, or the only one on the network;
- with several receivers, choose one with `--name "<name from list>"`;
- if mDNS is blocked (UDP 5353), it falls back to the last address that worked,
  or you can give one with `--host <ip>`.

If the TV restarts or gets a new address, the sender looks it up again and
reconnects on its own.

## Development

Everything runs inside `nix develop`:

```sh
nix develop
just sender     # build the sender
just receiver   # build the APK
just deploy     # install and launch on the Fire TV (FIRE_SPEAKER_DEVICE=ip:port to override)
just test
```

## License

MIT
