# Fire Speaker

Use a TV as a network speaker for your computer. Fire Speaker streams your
computer's audio over the local network to an Amazon Fire TV (tested on the
Fire TV Cube, 3rd gen) or another Android TV device.

There are two parts:

- **On the TV**: the Fire Speaker receiver app.
- **On the computer**: the Fire Speaker desktop app (Windows, macOS, Linux), or
  the `fire-speaker` command line tool.

The computer finds the TV by itself, as long as both are on the same network.

- `receiver/`: Android TV / Fire OS receiver app (Kotlin).
- `sender/`: Rust sender library and command line tool. Captures audio and streams it over RTP.
- `app/`: desktop app (Tauri), built on the sender.

## Download

Download from the [latest release](https://github.com/devpruthvi/fire-speaker/releases/latest):

| Device | File |
|---|---|
| TV | `fire-speaker-tv.apk` |
| Windows | `Fire Speaker_…_x64-setup.exe` (or `.msi`) |
| macOS (Apple silicon) | `Fire Speaker_…_aarch64.dmg` |
| Linux | `.deb` or `.AppImage` |
| Command line tool | `fire-speaker-linux-x86_64`, `fire-speaker-macos-aarch64`, `fire-speaker-windows-x86_64.exe` |

Every push to `master` also builds everything on GitHub Actions: the newest
builds are under **Artifacts** of the
[latest run](https://github.com/devpruthvi/fire-speaker/actions/workflows/build.yml?query=branch%3Amaster+is%3Asuccess)
(sign in to GitHub; each downloads as a zip).

The builds aren't signed with a publisher certificate, so Windows and macOS
warn the first time you open them (see below).

## 1. Install on the TV

### Amazon Fire TV (Fire TV Cube, Fire TV Stick)

1. **Turn on developer options.** Go to **Settings → My Fire TV → About**, select
   your device name seven times, and go back. **Developer Options** now appears
   under **My Fire TV**.
2. In **Developer Options**, turn on **ADB debugging** and allow apps from
   unknown sources. On some models this is **Install unknown apps**.
3. **Find the TV's IP address** under **Settings → My Fire TV → About → Network**.
4. **Install from your computer** with `adb` (Android platform tools):

   ```sh
   adb connect <tv-ip>:5555        # accept the prompt on the TV the first time
   adb install -r fire-speaker-tv.apk
   ```

   No computer handy for `adb`? Any "send files to TV" app that can open APKs
   works too.
5. **Open Fire Speaker** from **Apps** (or **Your Apps & Channels**) once. It
   shows "Waiting for a sender…" and starts by itself after the TV reboots.

### Google TV and other Android TV devices

For example the onn 4K box or Chromecast with Google TV. The receiver is built
for these too, but only the Fire TV Cube has been tested so far.

1. **Turn on developer options.** Go to **Settings → System → About**, select
   **Android TV OS build** seven times, then open **Settings → System → Developer
   options** and turn on **USB debugging** (and **Wireless debugging** or
   **Network debugging** if listed).
2. **Install with `adb`** as in step 4 above. Newer Google TV builds pair first:
   `adb pair <ip>:<port>` with the code shown under **Wireless debugging**.
3. **Open Fire Speaker** once from **Apps**.

### On the TV app

Use the remote to change, on the Fire Speaker screen:

- **Output**: *Built-in speaker* (the default; the Fire TV Cube has one), or
  *HDMI / system output* to play through the TV or the sound system it's
  connected to.
- **Volume**: the receiver's own volume (starts at 50 %).
- **Buffer target**: the delay. Lower is snappier, higher survives Wi-Fi hiccups.
- **Play test tone**: checks the sound path without a computer.

**Updating:** install the new APK the same way. If Android says the app isn't
installed or the package conflicts, the new APK was signed with a different key
(each build signs with a temporary key for now). Uninstall Fire Speaker first,
then install, and open it once again.

## 2. Install on the computer

### Windows (10 and 11)

1. **Run `Fire Speaker_…_x64-setup.exe`** from the release,
   or use the `.msi` instead.
2. **If SmartScreen** says "Windows protected your PC", choose **More info → Run anyway**.
3. **Open Fire Speaker** from the Start menu.
4. **If Windows Firewall asks**, allow Fire Speaker on **private networks**.
   Without that it can't find the TV.

### macOS (14.6 or later, Apple silicon)

1. **Open the `.dmg`** from the release and drag
   **Fire Speaker** to **Applications**.
2. **Open it.** macOS says it can't check the app for malware. Go to **System
   Settings → Privacy & Security**, find the Fire Speaker message, and choose
   **Open Anyway**. You only need to do this once.
3. **Allow the prompts.** Allow **local network** access so it can find the TV.
   The first time you stream the system audio, allow **System Audio Recording**.
   You can change both later under **System Settings → Privacy & Security**.

Intel Macs aren't built yet.

### Linux

You need PipeWire, the default sound server on most current desktops.

- **Debian, Ubuntu and derivatives:**

  ```sh
  sudo apt install "./Fire Speaker_0.1.0_amd64.deb"
  ```

- **Other distributions:** use the AppImage:

  ```sh
  chmod +x "Fire Speaker_0.1.0_amd64.AppImage"
  ./"Fire Speaker_0.1.0_amd64.AppImage"
  ```

**If you run a firewall**, allow mDNS (UDP port 5353) so the app can find the
TV. With `ufw`: `sudo ufw allow 5353/udp`.

### NixOS

Add the flake and enable the app, the sender service, or both:

```nix
# flake.nix
inputs.fire-speaker = {
  url = "github:devpruthvi/fire-speaker";
  inputs.nixpkgs.follows = "nixpkgs";
};

# configuration.nix (with inputs passed through specialArgs)
imports = [ inputs.fire-speaker.nixosModules.default ];

services.fire-speaker.app.enable = true;    # the desktop app

# Or stream all the time, in the background, as a user service:
# services.fire-speaker.enable = true;
# services.fire-speaker.createSink = true;  # the "Fire Speaker" output device
# services.fire-speaker.codec = "opus";     # on Wi-Fi

networking.firewall.allowedUDPPorts = [ 5353 ];  # mDNS, to find the TV
```

Then `sudo nixos-rebuild switch`. To update later, run
`nix flake update fire-speaker` and rebuild.

## 3. Stream

1. **Open the TV app**, or leave it running. It starts with the TV.
2. **Open Fire Speaker on the computer.** The TV appears under **TV** within a
   few seconds. Leave it on **Automatic** unless you have more than one TV.
3. **Choose what to stream** under **Audio**:
   - **Fire Speaker output** (Linux): the app adds a "Fire Speaker" output
     device. Choose it in your sound settings, or in one app only, and that
     audio goes to the TV instead of your speakers.
   - **Everything this computer plays**: the default output, captured as it
     plays (WASAPI loopback on Windows, a Core Audio tap on macOS). It keeps
     playing on the computer too, so turn the computer's own speakers down if
     you only want the TV.
   - **One output device**: any output. On Windows or macOS, install a virtual
     audio cable such as VB-CABLE (Windows) or BlackHole (macOS) and pick it
     here to get a dedicated "Fire Speaker" device, like on Linux.
4. **Pick the quality**: Opus on Wi-Fi, lossless PCM on Ethernet.
5. **Press Start streaming.** The meter moves when audio is playing.

Closing the window keeps streaming in the tray (menu bar on macOS). Quit from the
tray menu. **Open at login** and **Start streaming when the app opens** make it
fully hands-off.

Run only one sender at a time: the TV plays whichever started most recently,
so two senders (say, the app on two computers, or the app and the NixOS
service) keep taking the TV from each other.

## Command line

The `fire-speaker` tool (`fire-speaker-<os>-<arch>` in the release; rename it
to `fire-speaker`, and on macOS and Linux `chmod +x` it) does the same without a window:

```sh
fire-speaker stream                 # stream to the TV
fire-speaker stream --system-audio  # everything the computer plays
fire-speaker stream --device <id>   # one output device (see `fire-speaker devices`)
fire-speaker stream --codec opus    # compressed, for Wi-Fi
fire-speaker list                   # show the TVs on the network
fire-speaker devices                # show the output devices
fire-speaker monitor                # show levels of what would be streamed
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

## Troubleshooting

- **The TV isn't listed.** Check that the TV app is open, that both devices are
  on the same network (not a guest network), and that the computer's firewall
  allows UDP port 5353. Some routers block multicast between Wi-Fi and Ethernet;
  `fire-speaker stream --host <tv-ip>` works without discovery.
- **Streaming, but silent.** Check that the meter moves on the computer. If it
  doesn't, the chosen audio source isn't playing anything. If it moves, check the
  TV's **Output** setting and volume.
- **Dropouts on Wi-Fi.** Choose Opus and a larger delay (60–100 ms).
- **Sound from the wrong place.** The TV app plays through the device's
  built-in speaker by default. Set **Output** to **HDMI / system output** to hear
  it through the TV or its sound system, which also suits devices without a
  speaker of their own.

## Development

Everything runs inside `nix develop`:

```sh
nix develop
just sender     # build the sender
just app        # run the desktop app
just receiver   # build the APK
just deploy     # install and launch on the Fire TV (FIRE_SPEAKER_DEVICE=ip:port to override)
just test
just lint
```

## License

MIT
