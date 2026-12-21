{
  description = "Fire Speaker: use an Amazon Fire TV as a network speaker for your computer";

  inputs.nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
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
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.fire-speaker;
      });

      devShells = forAllSystems (
        pkgs:
        let
          androidComposition = pkgs.androidenv.composeAndroidPackages {
            platformVersions = [ android.minSdk android.compileSdk ];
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
              pipewire.dev
              # Android receiver
              jdk17
              gradle
              androidSdk
              # Workflow
              just
              sox # scripts/latency-test.sh
            ];

            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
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

      formatter = forAllSystems (pkgs: pkgs.nixfmt);
    };
}
