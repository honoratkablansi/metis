{
  description = "Metis - your light private project management system";

  # Uncomment after creating a public Cachix cache (see .github/workflows/nix.yml)
  # so NixOS users download prebuilt binaries instead of compiling from source:
  # nixConfig = {
  #   extra-substituters = [ "https://<your-cache>.cachix.org" ];
  #   extra-trusted-public-keys = [ "<your-cache>.cachix.org-1:<public-key>" ];
  # };

  inputs = {
    # Requires rustc >= 1.95 (edition 2024 + Midnight crates).
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
    in
    {
      packages = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        rec {
          metis = pkgs.callPackage ./nix/package.nix { };
          default = metis;
        });

      apps = forAllSystems (system: rec {
        metis = {
          type = "app";
          program = "${self.packages.${system}.metis}/bin/metis";
        };
        default = metis;
      });

      overlays.default = final: _prev: {
        metis = final.callPackage ./nix/package.nix { };
      };

      devShells = forAllSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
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
        {
          default = pkgs.mkShell {
            nativeBuildInputs = with pkgs; [
              rustc
              cargo
              clippy
              rustfmt
              pkg-config
              cmake
              clang
            ];
            buildInputs = runtimeLibs ++ (with pkgs; [
              openssl
              sqlite
              zstd
              dbus
            ]);
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath runtimeLibs;
            LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
          };
        });
    };
}
