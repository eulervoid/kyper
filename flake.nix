{
  description = "Kyper: a twin-stick PvPvE extraction game in Bevy";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    crane.url = "github:ipetkov/crane";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      crane,
      rust-overlay,
    }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forEachSystem =
        build:
        nixpkgs.lib.genAttrs systems (
          system:
          build (
            import nixpkgs {
              inherit system;
              overlays = [ (import rust-overlay) ];
            }
          )
        );

      kyperFor =
        pkgs:
        let
          inherit (pkgs) lib stdenv;
          toolchain = pkgs.rust-bin.stable.latest.default;
          craneLib = (crane.mkLib pkgs).overrideToolchain toolchain;

          # The workspace, its cargo config (rustflags) and the client's assets, shaders and
          # fonts; not the docs, tools or anything under target/.
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./.cargo
              ./crates
            ];
          };

          # What Bevy, cpal (sound) and gilrs (gamepads) link against on Linux, and load at
          # runtime (Vulkan, Wayland, X11).
          linuxRuntimeLibs = with pkgs; [
            alsa-lib
            udev
            vulkan-loader
            libxkbcommon
            wayland
            libx11
            libxcursor
            libxi
            libxrandr
          ];

          commonArgs = {
            inherit src;
            pname = "kyper";
            version = "0.1.0";
            strictDeps = true;
            nativeBuildInputs = [ pkgs.pkg-config ] ++ lib.optionals stdenv.hostPlatform.isLinux [ pkgs.makeWrapper ];
            buildInputs = lib.optionals stdenv.hostPlatform.isLinux linuxRuntimeLibs;
            cargoExtraArgs = "--workspace --bins --locked";
            # The test suite runs headless matches; run it with cargo, not in the build.
            doCheck = false;
          };

          cargoArtifacts = craneLib.buildDepsOnly commonArgs;
        in
        craneLib.buildPackage (
          commonArgs
          // {
            inherit cargoArtifacts;
            # The client looks for `assets` under BEVY_ASSET_ROOT (`kyper_client::asset_root`).
            postInstall = ''
              mkdir -p $out/share/kyper
              cp -r crates/kyper_client/assets $out/share/kyper/assets
              wrapProgram $out/bin/kyper \
                --set BEVY_ASSET_ROOT $out/share/kyper \
                ${lib.optionalString stdenv.hostPlatform.isLinux "--prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath linuxRuntimeLibs}"}
            '';
            nativeBuildInputs = commonArgs.nativeBuildInputs ++ [ pkgs.makeWrapper ];
            meta.mainProgram = "kyper";
          }
        );
    in
    {
      packages = forEachSystem (pkgs: rec {
        kyper = kyperFor pkgs;
        default = kyper;
      });

      apps = forEachSystem (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.kyper}/bin/kyper";
          meta.description = "The Kyper game client";
        };
        server = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.kyper}/bin/kyper_server";
          meta.description = "The Kyper headless server";
        };
      });
    };
}
