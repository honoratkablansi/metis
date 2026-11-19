# Development shell for Metis (Rust + GPUI) on NixOS.
# Usage: nix-shell --run 'cargo run'
{ pkgs ? import <nixpkgs> { } }:
let
  # The Rust toolchain comes from a pinned nixpkgs, so every shell gets the
  # same rustc >= 1.95 (rust-version in Cargo.toml; the Midnight crates need it).
  # Everything else stays on <nixpkgs>.
  rustPkgs = import (fetchTarball {
    url = "https://github.com/NixOS/nixpkgs/archive/e21fec321d73511849707a7585e4ea155ee4bf40.tar.gz";
    sha256 = "1zbwxnk9kghl14jk25k2xvjg8m4ncdq1x1w19lclpra1csgdcan9";
  }) { };
  rustToolchain = with rustPkgs; [ rustc cargo clippy rustfmt ];
  runtimeLibs = with pkgs; [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    fontconfig
    freetype
    libx11
    libxcursor
    libxrandr
    libxi
    libxcb
  ];
in
pkgs.mkShell {
  # cmake and a C compiler (from mkShell's stdenv) build aws-lc-sys and blst.
  nativeBuildInputs = rustToolchain ++ (with pkgs; [ pkg-config cmake clang ]);
  buildInputs = runtimeLibs ++ (with pkgs; [ openssl sqlite zstd ]);
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
}
