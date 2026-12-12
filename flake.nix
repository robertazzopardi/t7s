{
  description = "k9s-style TUIs: d7s (PostgreSQL/MySQL/MariaDB/SQLite), c8s (Docker), p7s (processes) and a4s (coding agents)";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      # Without this rust-overlay pins (and fetches) a second nixpkgs.
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, rust-overlay, ... }:
    let
      inherit (nixpkgs) lib;

      # x86_64-darwin is left out because nixpkgs 26.11 dropped support for it.
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];

      crates = [
        "d7s"
        "c8s"
        "p7s"
        "a4s"
      ];

      # Keep in sync with `rust-version` in Cargo.toml (the CI `msrv` job).
      # Used for the package builds, which pin exactly that toolchain.
      msrvVersion = "1.95.0";

      # Keep in sync with the nightly pin in `justfile` (`fmt`) and the CI
      # `fmt` job. rustfmt.toml uses nightly-only options.
      nightlyVersion = "2026-09-08";

      # Only the files the packages are built from, so editing flake.nix (or
      # anything else outside this set) does not invalidate the build.
      src = lib.fileset.toSource {
        root = ./.;
        fileset = lib.fileset.unions [
          ./Cargo.toml
          ./Cargo.lock
          ./crates
        ];
      };

      crateVersion = name: (lib.importTOML ./crates/${name}/Cargo.toml).package.version;

      perSystem =
        system:
        let
          # The shared, already-evaluated nixpkgs instance. Applying
          # rust-overlay as an overlay would force a full re-import of
          # nixpkgs per system; mkRustBin builds the same `rust-bin` set
          # directly on top of it.
          pkgs = nixpkgs.legacyPackages.${system};
          rust-bin = rust-overlay.lib.mkRustBin { } pkgs;

          # Packages build with the MSRV toolchain: rustc + cargo + std only.
          # `minimal` rather than `default`, which would also drag in
          # ~700 MiB of rust-docs.
          rustBuildToolchain = rust-bin.stable.${msrvVersion}.minimal;

          # The devShell tracks latest stable so `just clippy` and `just fmt`
          # see the same lints CI does (CI uses the default toolchain). The
          # MSRV stays enforced by rustBuildToolchain and CI's `msrv` job.
          rustToolchain = rust-bin.stable.latest.minimal.override {
            extensions = [
              "rustfmt"
              "clippy"
              "rust-src"
              "llvm-tools"
            ];
          };

          # Just the nightly rustfmt component (rustfmt.toml uses
          # nightly-only options), not the whole nightly toolchain.
          rustNightlyFmt = rust-bin.nightly.${nightlyVersion}.rustfmt;

          # Build with the pinned toolchain rather than nixpkgs' own
          # rustc/cargo, which would drag a second toolchain and LLVM into
          # every build. One platform shared by every crate.
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustBuildToolchain;
            rustc = rustBuildToolchain;
          };

          # Libraries the crates link against. d7s's Linux keyring uses
          # dbus-secret-service (libdbus). rusqlite is `bundled` (static
          # SQLite); tokio-postgres / TLS are rustls.
          packageInputs = [ pkgs.dbus ];

          # Build-time tools. pkg-config has to live here rather than above:
          # rustPlatform sets strictDeps, which keeps buildInputs off PATH and
          # skips their pkg-config setup hook.
          nativeTools = [ pkgs.pkg-config ];

          # nixpkgs' cargo-llvm-cov fails its own test suite here and is not
          # in the binary cache, so skip the check to make it installable.
          cargo-llvm-cov = pkgs.cargo-llvm-cov.overrideAttrs { doCheck = false; };

          mkCrate =
            name:
            rustPlatform.buildRustPackage {
              pname = name;
              version = crateVersion name;
              inherit src;

              # Same lockfile for every crate, so the vendored deps are a
              # single shared derivation.
              cargoLock.lockFile = ./Cargo.lock;

              buildInputs = packageInputs;
              # rustBuildToolchain first so rustc/cargo are the ones on PATH.
              nativeBuildInputs = [ rustBuildToolchain ] ++ nativeTools;

              # Only build/install the requested member of the workspace.
              cargoBuildFlags = [
                "--package"
                name
              ];
              cargoInstallFlags = [
                "--package"
                name
              ];

              # Tests run in CI (`just test`), not in the package build.
              doCheck = false;
            };

          packages = lib.genAttrs crates mkCrate;
        in
        {
          packages = packages // {
            default = packages.d7s;
          };

          # `nix flake check` builds every crate.
          checks = packages;

          devShells.default = pkgs.mkShell {
            buildInputs = packageInputs;
            nativeBuildInputs = nativeTools;

            # clang/mold are what ~/.cargo/config.toml links with
            # (`linker = "clang"`, `-C link-arg=-fuse-ld=mold`), so
            # `cargo build` needs both. None of this belongs in `mkCrate`: the
            # package sandbox sees no cargo config and only needs rustc/cargo.
            packages = [
              rustToolchain
              rust-bin.stable.latest.rust-analyzer
              pkgs.just
              pkgs.clang
              pkgs.mold
              cargo-llvm-cov
            ];

            # Nightly bin for `just fmt` / `just fmt-check`.
            RUST_NIGHTLY_BIN = "${rustNightlyFmt}/bin";

            # For rust-analyzer's std source navigation.
            RUST_SRC_PATH = "${rustToolchain}/lib/rustlib/src/rust/library";

            shellHook = ''
              echo "d7s development environment (rustc $(rustc --version | cut -d' ' -f2))"
              echo "Run \`just\` for the project commands"
            '';
          };

          formatter = pkgs.nixfmt;
        };

      # Turn { system = { packages = ...; ... }; } into the flake's
      # { packages.system = ...; ... } shape.
      bySystem = lib.genAttrs systems perSystem;
    in
    lib.genAttrs [
      "packages"
      "checks"
      "devShells"
      "formatter"
    ] (output: lib.mapAttrs (_: outputs: outputs.${output}) bySystem);
}
