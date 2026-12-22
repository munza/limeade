{
  description = "Limeade, a desktop app and command line tool for Colima";
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };
  outputs = { nixpkgs, rust-overlay, ... }:
    let
      pkgs = import nixpkgs {
        system = "aarch64-darwin";
        overlays = [ rust-overlay.overlays.default ];
      };
      toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      rustPlatform = pkgs.makeRustPlatform { cargo = toolchain; rustc = toolchain; };
      inherit (pkgs) lib;
      limeade = rustPlatform.buildRustPackage {
        pname = "limeade";
        version = (lib.importTOML ./Cargo.toml).workspace.package.version;
        # Only what the build reads, so that a change in the docs builds nothing.
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            ./Cargo.toml ./Cargo.lock ./crates ./docs/design/logo ./packaging/bundle.sh
          ];
        };
        cargoLock.lockFile = ./Cargo.lock;
        cargoBuildFlags = [ "-p" "limeade" "-p" "limeade-app" ];
        # GPUI reads its own source while it builds. Without this it asks cargo where that is, and
        # cargo cannot answer offline.
        preBuild = ''
          for source in $NIX_BUILD_TOP/cargo-vendor-dir/gpui-[0-9]*; do
            ln -s "$source" $NIX_BUILD_TOP/cargo-vendor-dir/gpui
          done
        '';
        # `just gate` runs the tests. They need a screen and sockets, which a build does not have.
        doCheck = false;
        postInstall = ''
          app=$out/Applications/Limeade.app
          sh packaging/bundle.sh $out/bin/limeade-app $version $app
          # Not a link: macOS finds the icon and the name from the real path of the program.
          rm $out/bin/limeade-app
          printf '#!/bin/sh\nexec "%s" "$@"\n' $app/Contents/MacOS/limeade-app > $out/bin/limeade-app
          chmod +x $out/bin/limeade-app
        '';
        nativeBuildInputs = with pkgs; [ removeReferencesTo rcodesign ];
        # Messages of the standard library name its source, and that would install the compiler too.
        postFixup = ''
          remove-references-to -t ${toolchain} $out/bin/limeade $app/Contents/MacOS/limeade-app
          rcodesign sign $app
        '';
        disallowedReferences = [ toolchain ];
        meta = {
          description = "Desktop app and command line tool for Colima";
          mainProgram = "limeade";
          platforms = [ "aarch64-darwin" ];
        };
      };
    in {
      packages.aarch64-darwin = { inherit limeade; default = limeade; };
      overlays.default = _: _: { inherit limeade; };
      devShells.aarch64-darwin.default = pkgs.mkShell {
        packages = [ toolchain ]
          ++ (with pkgs; [ just bacon cargo-nextest cargo-deny cargo-machete ]);
      };
    };
}
