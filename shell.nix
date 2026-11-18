# Development shell for Metis (Rust + GPUI) on NixOS.
# Usage: nix-shell --run 'cargo run'
{ pkgs ? import <nixpkgs> { } }:
let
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
  nativeBuildInputs = with pkgs; [ pkg-config cmake clang rustfmt clippy ];
  buildInputs = runtimeLibs ++ (with pkgs; [ openssl sqlite zstd ]);
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
}
