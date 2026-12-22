{
  lib,
  rustPlatform,
  pkg-config,
  cmake,
  pipewire,
}:

rustPlatform.buildRustPackage {
  pname = "fire-speaker";
  version = (lib.importTOML ../sender/Cargo.toml).package.version;

  src = lib.cleanSource ../sender;
  cargoLock.lockFile = ../sender/Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    cmake # opusic-sys builds a static libopus
    rustPlatform.bindgenHook
  ];
  buildInputs = [ pipewire ];
  # cmake is only for the bundled libopus; cargo drives the build.
  dontUseCmakeConfigure = true;

  meta = {
    description = "Stream computer audio to a Fire TV running the Fire Speaker receiver";
    homepage = "https://github.com/devpruthvi/fire-speaker";
    license = lib.licenses.mit;
    mainProgram = "fire-speaker";
    platforms = lib.platforms.linux;
  };
}
