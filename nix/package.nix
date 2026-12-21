{
  lib,
  rustPlatform,
  pkg-config,
  pipewire,
}:

rustPlatform.buildRustPackage {
  pname = "fire-speaker";
  version = (lib.importTOML ../sender/Cargo.toml).package.version;

  src = lib.cleanSource ../sender;
  cargoLock.lockFile = ../sender/Cargo.lock;

  nativeBuildInputs = [
    pkg-config
    rustPlatform.bindgenHook
  ];
  buildInputs = [ pipewire ];

  meta = {
    description = "Stream computer audio to a Fire TV running the Fire Speaker receiver";
    homepage = "https://github.com/nvpr/fire-speaker";
    license = lib.licenses.mit;
    mainProgram = "fire-speaker";
    platforms = lib.platforms.linux;
  };
}
