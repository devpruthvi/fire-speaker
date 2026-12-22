# NixOS module: runs the Fire Speaker sender as a systemd user service, and/or
# installs the desktop app.
#
#   imports = [ fire-speaker.nixosModules.default ];
#   services.fire-speaker.enable = true;      # the sender as a service
#   services.fire-speaker.app.enable = true;  # the desktop app (window + tray)
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.fire-speaker;
  inherit (lib)
    mkEnableOption
    mkIf
    mkMerge
    mkOption
    types
    optionals
    ;
in
{
  options.services.fire-speaker = {
    enable = mkEnableOption "the Fire Speaker sender, which streams an output device to a Fire TV (or other Android TV) running the Fire Speaker app";

    app = {
      enable = mkEnableOption ''
        the Fire Speaker desktop app. Run either the app or the service, not both:
        the TV plays the most recent sender, so the two would keep taking it from
        each other'';
      package = mkOption {
        type = types.package;
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.fire-speaker-app;
        defaultText = lib.literalExpression "fire-speaker.packages.\${pkgs.stdenv.hostPlatform.system}.fire-speaker-app";
        description = "The Fire Speaker app package to use.";
      };
    };

    package = mkOption {
      type = types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.fire-speaker;
      defaultText = lib.literalExpression "fire-speaker.packages.\${pkgs.stdenv.hostPlatform.system}.fire-speaker";
      description = "The fire-speaker package to use.";
    };

    host = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "192.168.8.21";
      description = ''
        IP address of the receiver. When null, the receiver is found over mDNS
        (the last-used one first, then the only one on the network).
      '';
    };

    name = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "Living Room Fire TV Cube";
      description = "mDNS name of the receiver to use. Ignored when `host` is set.";
    };

    codec = mkOption {
      type = types.enum [
        "l16"
        "opus"
      ];
      default = "l16";
      description = ''
        Codec on the wire: `l16` is uncompressed (about 1.5 Mbit/s, best on
        Ethernet); `opus` is compressed (about 256 kbit/s, best on Wi-Fi).
      '';
    };

    latencyMs = mkOption {
      type = types.nullOr (types.ints.between 20 150);
      default = null;
      example = 40;
      description = ''
        Jitter-buffer target on the receiver, in milliseconds. When null, the
        receiver uses its own setting (40 ms unless changed on the TV).
      '';
    };

    device = mkOption {
      type = types.str;
      default = "fire-speaker";
      description = "PipeWire sink (node.name) whose output is streamed.";
    };

    createSink = mkOption {
      type = types.bool;
      default = false;
      description = ''
        Create the `fire-speaker` null sink ("Fire Speaker") in PipeWire, so it
        appears in the desktop's sound output picker. Leave false if your
        configuration already defines that sink.
      '';
    };
  };

  config = mkMerge [
    (mkIf cfg.app.enable {
      environment.systemPackages = [ cfg.app.package ];
    })
    (mkIf cfg.enable {
      assertions = [
        {
          assertion = config.services.pipewire.enable;
          message = "services.fire-speaker needs services.pipewire.enable = true.";
        }
      ];

      environment.systemPackages = [ cfg.package ];

      services.pipewire.extraConfig.pipewire = mkIf cfg.createSink {
        "90-fire-speaker" = {
          "context.objects" = [
            {
              factory = "adapter";
              args = {
                "factory.name" = "support.null-audio-sink";
                "node.name" = cfg.device;
                "node.description" = "Fire Speaker";
                "media.class" = "Audio/Sink";
                "audio.position" = "FL,FR";
                "audio.rate" = 48000;
              };
            }
          ];
        };
      };

      systemd.user.services.fire-speaker = {
        description = "Fire Speaker sender";
        documentation = [ "https://github.com/devpruthvi/fire-speaker" ];
        # Start at login and whenever PipeWire (re)starts; stop with PipeWire.
        wantedBy = [
          "default.target"
          "pipewire.service"
        ];
        after = [ "pipewire.service" ];
        bindsTo = [ "pipewire.service" ];
        serviceConfig = {
          ExecStart = lib.escapeShellArgs (
            [
              (lib.getExe cfg.package)
              "stream"
              "--codec"
              cfg.codec
              "--device"
              cfg.device
            ]
            ++ optionals (cfg.host != null) [
              "--host"
              cfg.host
            ]
            ++ optionals (cfg.host == null && cfg.name != null) [
              "--name"
              cfg.name
            ]
            ++ optionals (cfg.latencyMs != null) [
              "--latency-ms"
              (toString cfg.latencyMs)
            ]
          );
          Restart = "on-failure";
          RestartSec = 5;
          # Logs go to the journal: journalctl --user -u fire-speaker
          Environment = [ "RUST_LOG_STYLE=never" ];
        };
      };
    })
  ];
}
