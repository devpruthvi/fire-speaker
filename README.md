# Fire Speaker

Use an Amazon Fire TV (tested on the Fire TV Cube, 3rd gen) as a network speaker
for your computer. It shows up as an ordinary output device ("Fire Speaker").

- `sender/`: Rust sender. Captures audio and streams it over RTP.
- `receiver/`: Android TV / Fire OS receiver app (Kotlin).

Work in progress. Full documentation will be added as the features land.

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
