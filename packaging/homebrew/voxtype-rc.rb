class VoxtypeRc < Formula
  desc "Push-to-talk voice-to-text for Linux and macOS (2.0 release candidate channel)"
  homepage "https://voxtype.io"
  version "2.0.0-rc.5"
  license "MIT"
  head "https://github.com/peteonrails/voxtype.git", branch: "v2/single-binary"

  conflicts_with "voxtype", because: "both install the voxtype binary"

  on_linux do
    on_intel do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0-rc.5/voxtype-2.0.0-rc.5-linux-x86_64"
      sha256 "d0205bcba01ef5563ab72e582eb8f272fd1e34bb73dc0b9a7870d40963b5820b"
    end

    on_arm do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0-rc.5/voxtype-2.0.0-rc.5-linux-aarch64"
      sha256 "36cab867e15ab56a1dbe426cab493f06f2ce1445d5511d090262083f0c6a2388"
    end

    depends_on "alsa-lib"
  end

  on_macos do
    url "https://github.com/peteonrails/voxtype/archive/refs/tags/v2.0.0-rc.5.tar.gz"
    sha256 "2f29d06c3f5f094a5ce207d6db5f292f24d7f59244fa3be2f4cd410df2024e3d"

    depends_on "pkg-config" => :build
    depends_on "rust" => :build
  end

  def install
    if OS.linux?
      binary = Hardware::CPU.arm? ? "voxtype-2.0.0-rc.5-linux-aarch64" : "voxtype-2.0.0-rc.5-linux-x86_64"
      bin.install binary => "voxtype"
    else
      system "cargo", "install", *std_cargo_args
    end
  end

  def post_install
    (var/"voxtype").mkpath
  end

  def caveats
    if OS.linux?
      <<~EOS
        Voxtype 2.0 release candidate (#{version}) installed — unified single binary
        with runtime CPU SIMD + Vulkan GPU via VoxASR.
        For stable releases instead, install `peteonrails/voxtype/voxtype`.

        Get started:
          1. Download a recommended model:
               voxtype setup first-run --download
          2. Configure your compositor hotkey (recommended, no input group needed):
               voxtype setup compositor hyprland   # or sway, river
             Or add yourself to the input group for evdev hotkeys:
               sudo usermod -aG input $USER
          3. Start the daemon (or use zero-daemon one-shot mode with 0 MB idle RAM):
               voxtype daemon
               # or: voxtype --oneshot record toggle
             Or install the systemd user service:
               voxtype setup systemd

        Install a typing driver for your desktop (e.g. wtype on Wayland, dotool, or ydotool).
        Check setup health anytime with: voxtype doctor
      EOS
    else
      <<~EOS
        Voxtype 2.0 release candidate (#{version}) installed to #{opt_bin}/voxtype.

        Get started:
          voxtype configure

        Grant Microphone and Accessibility permissions when prompted.
        More info: voxtype --help
      EOS
    end
  end

  service do
    run [opt_bin/"voxtype", "daemon"]
    keep_alive true
    log_path var/"log/voxtype.log"
    error_log_path var/"log/voxtype.log"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/voxtype --version")
  end
end
