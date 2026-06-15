{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    treefmt-nix = {
      url = "github:numtide/treefmt-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    inputs@{ flake-parts, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];

      imports = [ inputs.treefmt-nix.flakeModule ];

      perSystem =
        { pkgs, config, ... }:
        {
          # agentbox is a plain Rust CLI that shells out to the `smolvm` CLI at
          # runtime (must be installed separately, on PATH). It does not link
          # libkrun or depend on smolvm as a crate, so the devshell is just the
          # Rust toolchain.
          devShells.default = pkgs.mkShell {
            packages = with pkgs; [
              rustc
              cargo
              rustfmt
              clippy
              rust-analyzer
            ];
            RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          };

          packages.default = pkgs.rustPlatform.buildRustPackage {
            pname = "agentbox";
            version = "0.1.0";
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
          };

          checks.package = config.packages.default;

          treefmt = {
            projectRootFile = "flake.nix";

            settings = {
              excludes = [ "target/**" ];
            };

            programs = {
              nixfmt.enable = true;
              rustfmt.enable = true;
              taplo.enable = true;
            };
          };

          formatter = config.treefmt.build.wrapper;
        };
    };
}
