# Android development shell for Metis.
#
# Usage (from the repository root):
#   nix-shell android/shell.nix --run 'cd android && ./gradlew assembleDebug'
#
# Provides the Android SDK (build-tools 36.0.0, NDK 28.2, emulator and an
# API 36 x86_64 system image from nixpkgs), JDK 21, cargo-ndk and rustup.
#
# - Android's Rust standard libraries are not in nixpkgs' rustc, so Rust comes
#   from rustup. Once: `rustup target add aarch64-linux-android x86_64-linux-android`.
# - Current AndroidX libraries need compileSdk 37.1, which nixpkgs doesn't
#   package yet. The shell assembles a writable SDK in
#   ~/.local/share/metis/android-sdk: symlinks to the nixpkgs components, plus
#   platform 37.1 installed there once with sdkmanager (needs the network the
#   first time).
# - Gradle comes from the wrapper (android/gradlew): AGP 9.5 needs Gradle 9.
{ pkgs ? import <nixpkgs> {
    config = {
      allowUnfree = true;
      android_sdk.accept_license = true;
    };
  }
}:
let
  ndkVersion = "28.2.13676358";
  platform = "android-37.1";
  android = pkgs.androidenv.composeAndroidPackages {
    cmdLineToolsVersion = "19.0";
    platformToolsVersion = "latest";
    buildToolsVersions = [ "36.0.0" ];
    platformVersions = [ "36" ];
    includeNDK = true;
    ndkVersions = [ ndkVersion ];
    includeEmulator = true;
    includeSystemImages = true;
    systemImageTypes = [ "google_apis" ];
    abiVersions = [ "x86_64" ];
    includeSources = false;
    includeExtras = [ ];
  };
  nixSdk = "${android.androidsdk}/libexec/android-sdk";
in
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [
    android.androidsdk
    jdk21
    rustup
    cargo-ndk
    pkg-config
    cmake
    clang
    python3
  ];
  JAVA_HOME = "${pkgs.jdk21}";
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
  # aapt2 from Maven is a dynamically linked binary that NixOS can't run;
  # point the Android Gradle plugin at the one in the SDK instead.
  GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${nixSdk}/build-tools/36.0.0/aapt2";
  shellHook = ''
    sdk="''${XDG_DATA_HOME:-$HOME/.local/share}/metis/android-sdk"
    mkdir -p "$sdk/platforms"
    for c in build-tools cmake cmdline-tools emulator ndk platform-tools system-images; do
      ln -sfn "${nixSdk}/$c" "$sdk/$c"
    done
    # sdkmanager writes accepted licences here, so it must be writable.
    if [ ! -d "$sdk/licenses" ] || [ -L "$sdk/licenses" ]; then
      rm -f "$sdk/licenses"; cp -r "${nixSdk}/licenses" "$sdk/licenses"; chmod -R u+w "$sdk/licenses"
    fi
    ln -sfn "${nixSdk}/platforms/android-36" "$sdk/platforms/android-36"
    if [ ! -d "$sdk/platforms/${platform}" ]; then
      echo "metis: installing platforms;${platform} into $sdk" >&2
      yes 2>/dev/null | "${nixSdk}/cmdline-tools/19.0/bin/sdkmanager" --sdk_root="$sdk" "platforms;${platform}" >/dev/null 2>&1
      [ -f "$sdk/platforms/${platform}/android.jar" ] \
        || echo "metis: couldn't install ${platform}; builds will fail until it is there" >&2
    fi
    export ANDROID_HOME="$sdk" ANDROID_SDK_ROOT="$sdk"
    export ANDROID_NDK_HOME="$sdk/ndk/${ndkVersion}" ANDROID_NDK_ROOT="$sdk/ndk/${ndkVersion}"
  '';
}
