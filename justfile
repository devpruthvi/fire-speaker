# Run everything inside `nix develop`.

# adb address of the TV device; override with FIRE_SPEAKER_DEVICE=ip:port.
device := env_var_or_default("FIRE_SPEAKER_DEVICE", "192.168.8.21:5555")
app_id := "io.github.nvpr.firespeaker"
apk := "receiver/app/build/outputs/apk/debug/app-debug.apk"

default:
    @just --list

# Build the Rust sender (release).
sender:
    cargo build --release --manifest-path sender/Cargo.toml

# Run the desktop app (debug build).
app:
    cd app && cargo build && ./target/debug/fire-speaker-app

# Build the desktop app's installer for this platform (Linux: .deb).
app-bundle bundles="deb":
    cd app && cargo tauri build --bundles {{bundles}}

# Build the Android receiver APK (debug).
receiver:
    gradle -p receiver --console=plain :app:assembleDebug

# Build, install on the Fire TV, and launch.
deploy: receiver
    adb connect {{device}} >/dev/null
    adb -s {{device}} install -r {{apk}}
    adb -s {{device}} shell am start -n {{app_id}}/.MainActivity

# Render the TV app's banner and launcher icon from receiver/art/*.svg.
tv-icons:
    #!/usr/bin/env sh
    set -e
    res=receiver/app/src/main/res
    for d in mdpi:1 hdpi:1.5 xhdpi:2 xxhdpi:3 xxxhdpi:4; do
        n=${d%%:*}; f=${d##*:}
        mkdir -p $res/drawable-$n $res/mipmap-$n
        rsvg-convert -w $(awk "BEGIN{print int(160*$f)}") -h $(awk "BEGIN{print int(90*$f)}") \
            receiver/art/banner.svg -o $res/drawable-$n/banner.png
        size=$(awk "BEGIN{print int(48*$f)}")
        rsvg-convert -w $size -h $size receiver/art/icon.svg -o $res/mipmap-$n/ic_launcher.png
    done

# Wake the TV device and play a test tone on it (default 10 s).
tone ms="10000":
    adb connect {{device}} >/dev/null
    adb -s {{device}} shell input keyevent KEYCODE_WAKEUP
    adb -s {{device}} shell am start -n {{app_id}}/.MainActivity --ez test_tone true --ei tone_ms {{ms}}

# Follow the receiver's log on the TV device.
logs:
    adb -s {{device}} logcat -v time -s Speaker SpeakerService AudioOutput MediaReceiver ControlServer Advertiser Foreground FireSpeakerBoot FireSpeaker AndroidRuntime

# Run the Rust and Kotlin unit tests.
test:
    cargo test --manifest-path sender/Cargo.toml
    gradle -p receiver --console=plain test

# Lint the sender. Calls cargo-clippy directly, because cargo prefers
# $CARGO_HOME/bin (rustup shims, if any) over the Nix clippy on PATH.
lint:
    cd sender && cargo-clippy clippy --all-targets -- -D warnings
    cd sender && cargo-fmt fmt --check
    cd app && cargo-clippy clippy -- -D warnings
    cd app && cargo-fmt fmt --check
