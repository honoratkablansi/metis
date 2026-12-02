# Classic (non-flake) Nix entry point for Metis.
#
# By default this uses the same nixpkgs revision pinned in flake.lock so
# rustc >= 1.95 is guaranteed (even on older NixOS channels) and store hashes
# match `flake.nix` builds (sharing any binary cache).
#
# Usage:
#   nix-build
#   nix-env -if https://github.com/honoratkablansi/metis/archive/main.tar.gz
{ pkgs ? null }:
let
  lock = builtins.fromJSON (builtins.readFile ./flake.lock);
  locked = lock.nodes.nixpkgs.locked;
  defaultPkgs = import (builtins.fetchTarball {
    url = "https://github.com/${locked.owner}/${locked.repo}/archive/${locked.rev}.tar.gz";
    sha256 = locked.narHash;
  }) { };
  pkgs' = if pkgs == null then defaultPkgs else pkgs;
in
pkgs'.callPackage ./nix/package.nix { }
