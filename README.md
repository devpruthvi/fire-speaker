# Fire Speaker

Use an Amazon Fire TV (tested on the Fire TV Cube, 3rd gen) as a network speaker
for your computer. It shows up as an ordinary output device ("Fire Speaker").

- `sender/`: Rust sender. Captures audio and streams it over RTP.
- `app/`: desktop app (Tauri) for Windows, macOS and Linux, built on the sender.
- `receiver/`: Android TV / Fire OS receiver app (Kotlin).

Work in progress. Full documentation will be added as the features land.

## Desktop app

The Fire Speaker app runs on Windows, macOS (14.6 or later) and Linux. Pick the
TV, pick what to stream, and press **Start streaming**. Closing the window keeps
it streaming in the tray; it can open at login and start streaming by itself.

What it streams:

- **Fire Speaker output** (Linux): the app adds a "Fire Speaker" output device;
  choose it in your sound settings or in one app, and only that audio goes to the TV.
- **Everything this computer plays**: the default output, captured as it plays
  (WASAPI loopback on Windows, a Core Audio tap on macOS, which asks for
  permission the first time). It keeps playing on the computer too.
- **One output device**: any output, for example a virtual audio cable such as
  VB-CABLE or BlackHole if you want a dedicated "Fire Speaker" device on
  Windows or macOS.

Installers for each platform are built by CI on every push (see the Actions
tab). They are not signed: on Windows, SmartScreen asks once ("More info" →
"Run anyway"); on macOS, open the app with right-click → Open the first time.

Run only one sender at a time: the TV plays the most recent one, so the app and
the command line tool (or the NixOS service) would keep taking it from each other.

### NixOS

```nix
# flake.nix
inputs.fire-speaker = {
  url = "github:devpruthvi/fire-speaker";
  inputs.nixpkgs.follows = "nixpkgs";
};

# configuration.nix (with inputs passed through specialArgs)
imports = [ inputs.fire-speaker.nixosModules.default ];
services.fire-speaker.app.enable = true;  # the desktop app
# services.fire-speaker.enable = true;    # or the sender as a user service
```

## Command line

```sh
fire-speaker stream                 # stream to the TV
fire-speaker stream --system-audio  # everything the computer plays
fire-speaker stream --device <id>   # one output device (see `fire-speaker devices`)
fire-speaker list                   # show the TVs on the network
fire-speaker devices                # show the output devices
```

On Linux the default is the `fire-speaker` output device; elsewhere it is the
system audio.

### Finding the TV

There is nothing to configure when both are on the same network. The receiver
advertises itself over mDNS (`_firespeaker._udp`) and the sender finds it:

- it picks the receiver it used last time, or the only one on the network;
- with several receivers, choose one with `--name "<name from list>"` (or in the app);
- if mDNS is blocked (UDP 5353), it falls back to the last address that worked,
  or you can give one with `--host <ip>`.

If the TV restarts or gets a new address, the sender looks it up again and
reconnects on its own.

## Development

Everything runs inside `nix develop`:

```sh
nix develop
just sender     # build the sender
just app        # run the desktop app
just receiver   # build the APK
just deploy     # install and launch on the Fire TV (FIRE_SPEAKER_DEVICE=ip:port to override)
just test
```

## License

MIT
