{
  description = "Fire Speaker: use an Amazon Fire TV as a network speaker for your computer";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f (pkgsFor system));

      # Own nixpkgs instance: the Android SDK is unfree and needs its licence accepted.
      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          config = {
            allowUnfree = true;
            android_sdk.accept_license = true;
          };
        };

      # Keep in sync with receiver/app/build.gradle.kts.
      android = {
        minSdk = "28"; # Fire TV Cube 3rd gen: Fire OS 7, Android 9
        compileSdk = "36";
        buildTools = "36.1.0";
      };
    in
    {
      packages = forAllSystems (pkgs: {
        fire-speaker = pkgs.callPackage ./nix/package.nix { };
        fire-speaker-app = pkgs.callPackage ./nix/app.nix { };
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.fire-speaker;
      });

      devShells = forAllSystems (
        pkgs:
        let
          androidComposition = pkgs.androidenv.composeAndroidPackages {
            platformVersions = [
              android.minSdk
              android.compileSdk
            ];
            buildToolsVersions = [ android.buildTools ];
            includeEmulator = false;
            includeNDK = false;
            includeSystemImages = false;
            includeCmake = false;
          };
          androidSdk = androidComposition.androidsdk;
          sdkRoot = "${androidSdk}/libexec/android-sdk";
        in
        {
          default = pkgs.mkShell {
            packages = with pkgs; [
              # Rust sender
              rustc
              cargo
              rust-analyzer
              clippy
              rustfmt
              pkg-config
              clang
              cmake # bundled libopus
              pipewire.dev
              # Desktop app (Tauri)
              cargo-tauri
              webkitgtk_4_1
              gtk3
              libsoup_3
              openssl
              librsvg
              libayatana-appindicator
              xdotool
              # Android receiver
              jdk17
              gradle
              androidSdk
              # Workflow
              just
              sox # scripts/latency-test.sh
            ];

            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
            # Tauri loads the tray library at run time.
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [ pkgs.libayatana-appindicator ];
            ANDROID_HOME = sdkRoot;
            ANDROID_SDK_ROOT = sdkRoot;
            JAVA_HOME = pkgs.jdk17.home;
            # AGP otherwise downloads a dynamically linked aapt2 from Maven, which
            # only runs through nix-ld. A project property passed this way avoids
            # hard-coding a /nix/store path in gradle.properties.
            GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${sdkRoot}/build-tools/${android.buildTools}/aapt2";
          };
        }
      );

      nixosModules.default = import ./nix/module.nix self;
      nixosModules.fire-speaker = self.nixosModules.default;

      # `nix flake check` evaluates the module in a minimal NixOS system.
      checks = forAllSystems (
        pkgs:
        let
          system = pkgs.stdenv.hostPlatform.system;
          eval = nixpkgs.lib.nixosSystem {
            inherit system;
            modules = [
              self.nixosModules.default
              {
                boot.isContainer = true;
                system.stateVersion = "26.11";
                services.pipewire.enable = true;
                services.fire-speaker = {
                  enable = true;
                  codec = "opus";
                  latencyMs = 60;
                  createSink = true;
                };
              }
            ];
          };
          unit = eval.config.systemd.user.services.fire-speaker;
        in
        {
          package = self.packages.${system}.fire-speaker;
          module = pkgs.writeText "fire-speaker-module-check" ''
            ${unit.serviceConfig.ExecStart}
            ${builtins.toJSON eval.config.services.pipewire.extraConfig.pipewire}
          '';
        }
      );

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
