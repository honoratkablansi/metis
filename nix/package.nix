{ lib
, rustPlatform
, pkg-config
, cmake
, clang
, libclang
, patchelf
, wayland
, libxkbcommon
, vulkan-loader
, libGL
, fontconfig
, freetype
, libx11
, libxcursor
, libxrandr
, libxi
, libxcb
, openssl
, sqlite
, zstd
, dbus
, version ? null
}:
let
  root = ./..;

  # Derive the release version from the first "## vX.Y.Z" heading in CHANGELOG.md
  # (kept in sync with release tags by .github/workflows/release.yml), falling
  # back to Cargo.toml.
  changelogLines = lib.splitString "\n" (builtins.readFile (root + "/CHANGELOG.md"));
  releaseHeadings = builtins.filter (lib.hasPrefix "## v") changelogLines;
  resolvedVersion =
    if version != null then
      version
    else if releaseHeadings != [ ] then
      lib.removePrefix "## v" (builtins.head releaseHeadings)
    else
      (builtins.fromTOML (builtins.readFile (root + "/Cargo.toml"))).package.version;

  # Exclude untracked/large prover keys inside midnight/team and midnight/stake
  # (only midnight/contract/managed/notary/keys/notarize.prover is compiled in).
  notProverFile = lib.fileset.fileFilter (file: !file.hasExt "prover");

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/build.rs")
      (root + "/src")
      (root + "/crates")
      (root + "/vendor")
      (root + "/assets")
      (root + "/packaging")
      (root + "/midnight/contract/managed/notary/keys")
      (root + "/midnight/contract/managed/notary/zkir")
      (notProverFile (root + "/midnight/team/managed/team/keys"))
      (root + "/midnight/team/managed/team/zkir")
      (notProverFile (root + "/midnight/stake/managed/habit_stake/keys"))
      (root + "/midnight/stake/managed/habit_stake/zkir")
      (notProverFile (root + "/midnight/stake/managed/habit_stake_dev/keys"))
      (root + "/midnight/stake/managed/habit_stake_dev/zkir")
    ];
  };

  # GPUI loads Vulkan, Wayland, X11/XCB, fontconfig and freetype via dlopen at
  # runtime, so their library paths must be present in the binary's RUNPATH.
  runtimeLibs = [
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
rustPlatform.buildRustPackage {
  pname = "metis";
  version = resolvedVersion;

  inherit src;

  cargoLock.lockFile = root + "/Cargo.lock";

  cargoBuildFlags = [ "-p" "metis" ];
  cargoTestFlags = [ "-p" "metis" ];

  # Unit tests run in CI; skip during Nix package builds to avoid slow ZK test
  # runs and desktop environment dependencies inside the sandbox.
  doCheck = false;

  nativeBuildInputs = [
    pkg-config
    cmake
    clang
    patchelf
  ];

  # cmake is only used by Cargo build scripts (aws-lc-sys, blst), not as the
  # top-level configure phase.
  dontUseCmakeConfigure = true;

  buildInputs = runtimeLibs ++ [
    openssl
    sqlite
    zstd
    dbus
  ];

  LIBCLANG_PATH = "${libclang.lib}/lib";
  METIS_VERSION = resolvedVersion;

  # Recent nixpkgs rust hooks set AWS_LC_SYS_USE_SYSTEM=1, which fails unless a
  # system AWS-LC is installed; build aws-lc-sys from its vendored source instead.
  preBuild = ''
    unset AWS_LC_SYS_USE_SYSTEM
  '';

  postInstall = ''
    install -Dm644 packaging/metis.desktop $out/share/applications/metis.desktop
    install -Dm644 packaging/metis.png $out/share/icons/hicolor/256x256/apps/metis.png
    install -Dm644 packaging/metis.svg $out/share/icons/hicolor/scalable/apps/metis.svg
  '';

  postFixup = ''
    patchelf --add-rpath "${lib.makeLibraryPath runtimeLibs}" $out/bin/metis
  '';

  meta = with lib; {
    description = "Your light private project management system";
    homepage = "https://github.com/honoratkablansi/metis";
    license = licenses.asl20;
    mainProgram = "metis";
    platforms = platforms.linux;
  };
}
