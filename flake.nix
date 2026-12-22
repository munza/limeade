{
  description = "Rust toolchain and tools for colima-gui";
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
    in {
      devShells.aarch64-darwin.default = pkgs.mkShell {
        packages = [ (pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml) ]
          ++ (with pkgs; [ just bacon cargo-nextest cargo-deny cargo-machete ]);
      };
    };
}
