# Package set parameterized over the caller's package set, so overlay
# consumers build against their own nixpkgs (with their overlays applied)
# instead of this flake's locked one.
{
  pkgs,
  # CUDA has a non-free license (CUDA EULA), so the CUDA variants need an
  # allowUnfree + cudaSupport package set. The flake passes a separate
  # pkgsCuda import; overlay consumers whose nixpkgs already allows unfree
  # can leave the default. See: https://github.com/peteonrails/voxtype/issues/135
  pkgsCuda ? pkgs,
  src,
}:
let
  # Common build inputs for all variants
  commonNativeBuildInputs = with pkgs; [
    cmake
    pkg-config
    clang
    llvmPackages.libclang
    git  # Required by whisper.cpp cmake
  ];

  commonBuildInputs = with pkgs; [
    alsa-lib
    openssl
    sqlite
  ];

  # Cargo.lock contains pinned Git dependencies (openvino-rs and voxasr).
  # Nix requires an explicit fixed-output hash for every Git dependency
  # before it can vendor the lockfile.
  commonCargoLock = {
    lockFile = src + "/Cargo.lock";
    outputHashes = {
      "openvino-finder-0.11.0" = "sha256-nQWeHNdLlRk+owh3B6VpArAG2dr66HeBI2RHfDhyvvU=";
      "openvino-genai-0.11.0" = "sha256-nQWeHNdLlRk+owh3B6VpArAG2dr66HeBI2RHfDhyvvU=";
      "openvino-genai-sys-0.11.0" = "sha256-nQWeHNdLlRk+owh3B6VpArAG2dr66HeBI2RHfDhyvvU=";
      "openvino-sys-0.11.0" = "sha256-nQWeHNdLlRk+owh3B6VpArAG2dr66HeBI2RHfDhyvvU=";
      "voxasr-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-arm-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-core-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-hexagon-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-metal-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-tinyasr-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-vk-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
      "voxasr-x86-0.1.0" = "sha256-4wnbAfbqPeVVln7crH1BKEsh8+3Vu/nE34n9/yzZYj0=";
    };
  };

  # Runtime dependencies wrapped into PATH
  runtimeDeps = with pkgs; [
    wtype         # Wayland typing
    dotool        # Universal typing backend via uinput
    wl-clipboard  # Wayland clipboard (wl-copy, wl-paste)
    ydotool       # Alternative typing backend (X11 and Wayland)
    xdotool       # X11 typing fallback
    xclip         # X11 clipboard fallback
    libnotify     # Desktop notifications
    pciutils      # GPU detection (lspci)
  ];

  # Tools the meeting features shell out to. These go on the wrapper
  # PATH with --suffix rather than --prefix: pactl and parec talk to the
  # user's running sound server, so a system copy matching it wins and
  # these are only the fallback.
  #
  # pipewire (pw-play, pw-dump, pw-link) is deliberately left out. Those tools
  # only work against a running PipeWire, and NixOS's PipeWire module
  # already puts the package in environment.systemPackages whenever the
  # service is on. Bundling it would add ~300 MiB to the closure.
  # Playback falls back to paplay from pulseaudio below.
  meetingRuntimeDeps = with pkgs; [
    ffmpeg-headless  # retained meeting audio and playback decoding
    pulseaudio       # parec, pactl (loopback capture), paplay
    xdg-utils        # xdg-open from the meeting view
    bubblewrap       # bwrap, the meeting assistant's codex jail
  ];

  # Basics voxtype shells out to outside the meeting features. NixOS
  # always has them, but Nix elsewhere and the build sandbox may not,
  # so they are fallbacks on the same --suffix PATH.
  baseRuntimeDeps = with pkgs; [
    curl   # model downloads (voxtype setup) and the announcement clip
    which  # output driver probes (wtype, dotool, ydotool, ...)
  ];

  version = (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml"))).package.version;

  runtimePathArgs = ''
    --prefix PATH : ${pkgs.lib.makeBinPath runtimeDeps} \
    --suffix PATH : ${pkgs.lib.makeBinPath (meetingRuntimeDeps ++ baseRuntimeDeps)}'';

  # voxasr-vk dlopens libvulkan.so.1 and output/portal dlopens libxkbcommon.so.0
  # at runtime; suffixing them keeps /run/opengl-driver/lib ahead of vulkan-loader
  # for host GPU ICDs on NixOS while letting GNOME portal layout checks run (#1320).
  dlopenLibArgs = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
    --suffix LD_LIBRARY_PATH : "${pkgs.lib.makeLibraryPath [ pkgs.vulkan-loader pkgs.libxkbcommon ]}"'';

  # Wrap a package with runtime dependencies
  wrapVoxtype = pkg: pkgs.symlinkJoin {
    name = "${pkg.pname or "voxtype"}-wrapped-${pkg.version}";
    paths = [ pkg ];
    buildInputs = [ pkgs.makeWrapper ];
    postBuild = ''
      wrapProgram $out/bin/voxtype \
        ${runtimePathArgs} \
        ${dlopenLibArgs}
    '';
    inherit (pkg) meta;
  };

  # Unified 2.0 voxtype derivation (unwrapped). Backed unconditionally by
  # pure-Rust voxasr with runtime CPU SIMD dispatch and dlopen Vulkan GPU.
  voxtypeUnwrapped = pkgs.rustPlatform.buildRustPackage {
    pname = "voxtype";
    inherit version src;

    cargoLock = commonCargoLock;

    nativeBuildInputs = commonNativeBuildInputs;
    buildInputs = commonBuildInputs;
    # The meeting assistant tests resolve codex only when bwrap is on
    # PATH, as it is at runtime through meetingRuntimeDeps.
    # curl: the announcement fetch tests run it against file:// URLs.
    # which: the history focus test puts it on its child's PATH for
    # the output driver probes.
    nativeCheckInputs = with pkgs; [ dbus python3 bubblewrap curl which util-linux ];

    # Run checkPhase in debug profile so linking ~20 unit/integration test
    # binaries takes ~3-4 min instead of ~38 min of release-LTO linking.
    checkType = "debug";

    # This test runs codex inside the real bwrap jail, which bind-mounts
    # the host's /usr. The Nix build sandbox has no /usr.
    checkFlags = [
      "--skip=meeting::assistant::tests::codex_runs_in_a_jail_that_hides_home"
    ];

    # output/portal tests dlopen libxkbcommon.so.0 to compile XKB layouts (#1320).
    preCheck = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
      export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath [ pkgs.libxkbcommon ]}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    '';

    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

    # Use Thin LTO in Nix builds so checkPhase test linking stays within
    # 4-core ARM runner memory/time budgets while keeping opt-level = 3.
    CARGO_PROFILE_RELEASE_LTO = "thin";
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "8";

    # Portable x86-64-v2 baseline; voxasr-x86 runtime-dispatches AVX2 and
    # AVX-512 kernels.
    RUSTFLAGS = pkgs.lib.optionalString (pkgs.stdenv.hostPlatform.system == "x86_64-linux")
      "-C target-cpu=x86-64-v2";

    # Install shell completions and default config
    # Note: systemd service is NOT installed here because it contains
    # hardcoded FHS paths (/usr/bin/voxtype) that don't work on NixOS.
    # Use the Home Manager module with service.enable = true instead,
    # which generates a service with the correct Nix store path.
    postInstall = ''
      # Shell completions
      install -Dm644 packaging/completions/voxtype.bash \
        $out/share/bash-completion/completions/voxtype
      install -Dm644 packaging/completions/voxtype.zsh \
        $out/share/zsh/site-functions/_voxtype
      install -Dm644 packaging/completions/voxtype.fish \
        $out/share/fish/vendor_completions.d/voxtype.fish

      # Default config
      install -Dm644 config/default.toml \
        $out/share/voxtype/default-config.toml

      # Native messaging host for the meeting speaker browser
      # extension, which runs $out/bin/voxtype.
      install -Dm755 packaging/scripts/meeting-speaker-host \
        $out/lib/voxtype/meeting-speaker-host

      # Quickshell QML tree (OSD and the standalone meeting view), laid
      # out as scripts/package.sh does. `voxtype setup quickshell` and
      # the voxtype-osd-quickshell launcher find it at
      # <binary>/../share/voxtype/quickshell.
      mkdir -p $out/share/voxtype/quickshell
      tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C quickshell . | tar -xf - -C $out/share/voxtype/quickshell
      find $out/share/voxtype/quickshell -type f -exec chmod 644 {} \;
      find $out/share/voxtype/quickshell -type d -exec chmod 755 {} \;

      # Meeting speaker browser extension, unpacked, for Chrome's
      # "Load unpacked". `voxtype setup browser-extension` names this
      # path; the manifest's key pins the ID the native host allows.
      mkdir -p $out/share/voxtype/browser-extension
      cp -r browser-extension/extension/. $out/share/voxtype/browser-extension/
      find $out/share/voxtype/browser-extension -type f -exec chmod 644 {} \;
      find $out/share/voxtype/browser-extension -type d -exec chmod 755 {} \;

      # Omarchy Settings plugin, staged by the script every package
      # uses. Unused without Omarchy, shipped for parity.
      bash scripts/stage-omarchy-plugin.sh omarchy-plugin \
        $out/share/voxtype/omarchy-plugin

      # Desktop entries, the launcher the configure entry runs, and
      # the hicolor icon the entries name.
      install -Dm755 packaging/scripts/voxtype-configure-launcher \
        $out/bin/voxtype-configure-launcher
      install -Dm644 packaging/io.voxtype.Settings.desktop \
        $out/share/applications/io.voxtype.Settings.desktop
      install -Dm644 packaging/io.voxtype.Meetings.desktop \
        $out/share/applications/io.voxtype.Meetings.desktop
      install -Dm644 packaging/io.voxtype.History.desktop \
        $out/share/applications/io.voxtype.History.desktop
      install -Dm644 assets/icon.svg \
        $out/share/icons/hicolor/scalable/apps/voxtype.svg
      install -Dm644 assets/icon.png \
        $out/share/icons/hicolor/128x128/apps/voxtype.png
    '';

    meta = with pkgs.lib; {
      description = "Push-to-talk voice-to-text for Linux";
      longDescription = ''
        Voxtype is a push-to-talk voice-to-text daemon for Linux.
        Hold a hotkey while speaking, release to transcribe and output
        text at your cursor position. Runs Whisper, Parakeet, Cohere,
        Nemotron, Canary, Qwen3-ASR, Moonshine, Paraformer, SenseVoice,
        Dolphin, Omnilingual, GigaAM, Kyutai, and Voxtral natively through
        VoxASR with runtime CPU SIMD and Vulkan GPU acceleration.
      '';
      homepage = "https://voxtype.io";
      license = licenses.mit;
      maintainers = []; # Add NixOS maintainers when upstreaming
      platforms = [ "x86_64-linux" "aarch64-linux" ];
      mainProgram = "voxtype";
    };
  };

  voxtypeWrapped = wrapVoxtype voxtypeUnwrapped;

  # OSD frontend packages. The launcher binary (`voxtype-osd`) ships
  # with every main voxtype package, these provide the GUI frontend
  # the launcher execs into.
  osdNative = pkgs.rustPlatform.buildRustPackage {
    pname = "voxtype-osd-native";
    inherit version src;

    cargoLock = commonCargoLock;

    nativeBuildInputs = commonNativeBuildInputs ++ [ pkgs.makeWrapper ];
    buildInputs = commonBuildInputs;

    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

    buildFeatures = [ "osd-native" ];
    cargoBuildFlags = [ "--bin" "voxtype-osd-native" ];

    # Skip running the full lib test suite, this package only ships the OSD bin.
    doCheck = false;

    # Pure Rust Wayland client: no libraries to dlopen. It runs
    # `fc-match` to find its font.
    postFixup = ''
      wrapProgram $out/bin/voxtype-osd-native \
        --prefix PATH : "${pkgs.lib.makeBinPath [ pkgs.fontconfig ]}"
    '';

    meta = with pkgs.lib; {
      description = "Lightweight software-rendered Wayland on-screen display frontend for voxtype";
      homepage = "https://voxtype.io";
      license = licenses.mit;
      maintainers = [];
      platforms = [ "x86_64-linux" "aarch64-linux" ];
      mainProgram = "voxtype-osd-native";
    };
  };

  osdGtk4 = pkgs.rustPlatform.buildRustPackage {
    pname = "voxtype-osd-gtk4";
    inherit version src;

    cargoLock = commonCargoLock;

    nativeBuildInputs = commonNativeBuildInputs ++ [ pkgs.wrapGAppsHook4 ];
    buildInputs = commonBuildInputs ++ [ pkgs.gtk4-layer-shell ];

    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

    buildFeatures = [ "osd-gtk4" ];
    cargoBuildFlags = [ "--bin" "voxtype-osd-gtk4" ];

    # Skip running the full lib test suite, this package only ships the OSD bin.
    doCheck = false;

    meta = with pkgs.lib; {
      description = "GTK4 on-screen display frontend for voxtype";
      homepage = "https://voxtype.io";
      license = licenses.mit;
      maintainers = [];
      platforms = [ "x86_64-linux" "aarch64-linux" ];
      mainProgram = "voxtype-osd-gtk4";
    };
  };

  # The meetings window (`voxtype meeting view` on desktops without
  # Quickshell). Plain GTK4 in a normal window, so no layer-shell.
  # The daemon finds it on PATH, so install it beside any voxtype
  # package (home.packages, environment.systemPackages).
  meetingsGtk4 = pkgs.rustPlatform.buildRustPackage {
    pname = "voxtype-meetings-gtk4";
    inherit version src;

    cargoLock = commonCargoLock;

    nativeBuildInputs = commonNativeBuildInputs ++ [ pkgs.wrapGAppsHook4 ];
    buildInputs = commonBuildInputs ++ [ pkgs.gtk4 ];

    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";

    buildFeatures = [ "meetings-gtk4" ];
    cargoBuildFlags = [ "--bin" "voxtype-meetings-gtk4" ];

    # Skip running the full lib test suite, this package only ships the window.
    doCheck = false;

    meta = with pkgs.lib; {
      description = "GTK4 meetings window for voxtype";
      homepage = "https://voxtype.io";
      license = licenses.mit;
      maintainers = [];
      platforms = [ "x86_64-linux" "aarch64-linux" ];
      mainProgram = "voxtype-meetings-gtk4";
    };
  };

in {
  inherit runtimeDeps;

  packages = {
    # Unified 2.0 wrapped binary (CPU SIMD + runtime Vulkan GPU).
    # Legacy 1.x variant names remain as aliases so existing NixOS configs
    # upgrade seamlessly without edits.
    default = voxtypeWrapped;
    vulkan = voxtypeWrapped;
    rocm = voxtypeWrapped;
    onnx = voxtypeWrapped;
    onnx-cuda = voxtypeWrapped;
    onnx-migraphx = voxtypeWrapped;
    parakeet = voxtypeWrapped;
    parakeet-cuda = voxtypeWrapped;
    parakeet-migraphx = voxtypeWrapped;
    onnx-rocm = voxtypeWrapped;
    parakeet-rocm = voxtypeWrapped;

    # OSD frontends (installable alongside any voxtype package)
    osd-native = osdNative;
    osd-gtk4 = osdGtk4;

    # The GTK4 meetings window (installable alongside any voxtype package)
    meetings-gtk4 = meetingsGtk4;

    # Unwrapped package (and backwards-compatible aliases)
    voxtype-unwrapped = voxtypeUnwrapped;
    voxtype-vulkan-unwrapped = voxtypeUnwrapped;
    voxtype-rocm-unwrapped = voxtypeUnwrapped;
    voxtype-onnx-unwrapped = voxtypeUnwrapped;
    voxtype-onnx-cuda-unwrapped = voxtypeUnwrapped;
    voxtype-onnx-migraphx-unwrapped = voxtypeUnwrapped;
    voxtype-parakeet-unwrapped = voxtypeUnwrapped;
    voxtype-parakeet-cuda-unwrapped = voxtypeUnwrapped;
    voxtype-parakeet-migraphx-unwrapped = voxtypeUnwrapped;
    voxtype-onnx-rocm-unwrapped = voxtypeUnwrapped;
    voxtype-parakeet-rocm-unwrapped = voxtypeUnwrapped;
  };
}
