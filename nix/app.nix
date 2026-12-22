{
  lib,
  rustPlatform,
  cargo-tauri,
  pkg-config,
  cmake,
  wrapGAppsHook3,
  pipewire,
  webkitgtk_4_1,
  gtk3,
  libsoup_3,
  openssl,
  librsvg,
  glib-networking,
  xdotool,
  libayatana-appindicator,
}:

rustPlatform.buildRustPackage {
  pname = "fire-speaker-app";
  version = (lib.importTOML ../app/Cargo.toml).package.version;

  # The app and the sender library it builds on.
  src = lib.fileset.toSource {
    root = ../.;
    fileset =
      lib.fileset.difference
        (lib.fileset.unions [
          ../sender
          ../app
        ])
        (
          lib.fileset.unions [
            (lib.fileset.maybeMissing ../sender/target)
            (lib.fileset.maybeMissing ../app/target)
            (lib.fileset.maybeMissing ../app/gen)
          ]
        );
  };
  cargoLock.lockFile = ../app/Cargo.lock;
  cargoRoot = "app";
  buildAndTestSubdir = "app";

  nativeBuildInputs = [
    cargo-tauri.hook # cargo tauri build, then installs the .deb's contents
    pkg-config
    cmake # bundled libopus
    rustPlatform.bindgenHook # pipewire-sys
    wrapGAppsHook3
  ];
  buildInputs = [
    pipewire
    webkitgtk_4_1
    gtk3
    libsoup_3
    openssl
    librsvg
    glib-networking
    xdotool
    libayatana-appindicator # also checked for by the bundler
  ];
  dontUseCmakeConfigure = true;

  # The tray icon library is loaded at run time.
  preFixup = ''
    gappsWrapperArgs+=(--prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath [ libayatana-appindicator ]})
  '';

  meta = {
    description = "Fire Speaker desktop app: stream your computer's audio to a TV";
    homepage = "https://github.com/devpruthvi/fire-speaker";
    license = lib.licenses.mit;
    mainProgram = "fire-speaker-app";
    platforms = lib.platforms.linux;
  };
}
