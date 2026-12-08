{
  description = "ratatoist, a keyboard-first terminal client for Todoist";

  inputs = {
    # nixos-26.05 as of 2026-11-01. Bump to a commit at least two weeks old,
    # then update flake.lock as docs/releasing.md describes.
    nixpkgs.url = "github:NixOS/nixpkgs/64aec40e18595d342f25f120069f2cb63c3947b4";
    crane.url = "github:ipetkov/crane/v0.24.0";
  };

  outputs =
    {
      self,
      nixpkgs,
      crane,
    }:
    let
      # The platforms the release ships for.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      ratatoistFor =
        pkgs:
        let
          craneLib = crane.mkLib pkgs;
          commonArgs = {
            # The built-in themes and the fixture account are compiled in with include_str!.
            src = pkgs.lib.cleanSourceWith {
              src = ./.;
              filter =
                path: type:
                craneLib.filterCargoSources path type || builtins.match ".*\\.json$" path != null;
            };
            strictDeps = true;
            # CI runs the test suite with insta and the fake server; this build
            # checks that ratatoist compiles and links.
            doCheck = false;
          };
        in
        craneLib.buildPackage (
          commonArgs
          // {
            cargoArtifacts = craneLib.buildDepsOnly commonArgs;
            meta = {
              description = "A keyboard-first terminal client for Todoist";
              homepage = "https://github.com/cxrlos/ratatoist";
              license = with pkgs.lib.licenses; [
                mit
                asl20
              ];
              mainProgram = "ratatoist";
            };
          }
        );
    in
    {
      packages = forAllSystems (pkgs: {
        default = ratatoistFor pkgs;
      });

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.default}/bin/ratatoist";
          meta.description = "Run ratatoist";
        };
      });

      checks = forAllSystems (pkgs: {
        ratatoist = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          # rustup, as in CI, so `cargo +1.88 check` reaches the MSRV
          # toolchain next to stable.
          packages = [
            pkgs.rustup
            pkgs.cargo-deny
            pkgs.cargo-insta
          ];
          shellHook = ''
            rustup toolchain list | grep -q '^stable' \
              || rustup toolchain install stable --profile minimal --component rustfmt,clippy
            rustup toolchain list | grep -q '^1\.88' \
              || rustup toolchain install 1.88 --profile minimal
            rustup show active-toolchain >/dev/null 2>&1 || rustup default stable
          '';
        };
      });
    };
}
