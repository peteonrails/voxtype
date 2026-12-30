class Voxtype < Formula
  desc "Push-to-talk voice-to-text for Linux and macOS"
  homepage "https://voxtype.io"
  version "2.0.0"
  license "MIT"
  head "https://github.com/peteonrails/voxtype.git", branch: "main"

  conflicts_with "voxtype-rc", because: "both install a `voxtype` binary"

  on_linux do
    on_intel do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-linux-x86_64"
      sha256 "34e097e00f46ffc45d16fbbd5511cf931986159349102cecc4c90f6782ba91de"
    end

    on_arm do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-linux-aarch64"
      sha256 "7f820d448fd50e603751a5ae7bc6c52dedde3b2ea82817991b0c9e552e8243b4"
    end

    depends_on "alsa-lib"
  end

  on_macos do
    url "https://github.com/peteonrails/voxtype/archive/refs/tags/v2.0.0.tar.gz"
    sha256 "9362ca5f6870f6ce2dc68041c471ebce458007f065f69a03e0f3d331e9c5c677"

    depends_on "pkg-config" => :build
    depends_on "rust" => :build
  end

  def install
    if OS.linux?
      binary = Hardware::CPU.arm? ? "voxtype-2.0.0-linux-aarch64" : "voxtype-2.0.0-linux-x86_64"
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
        Voxtype 2.0 unified binary installed (runtime CPU SIMD + Vulkan GPU via VoxASR).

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

        Upgrading from 1.x? Check for retired ONNX models or old shims with:
          voxtype setup migrate

        Install a typing driver for your desktop (e.g. wtype on Wayland, dotool, or ydotool).
        Check setup health anytime with: voxtype doctor
      EOS
    else
      <<~EOS
        Voxtype has been installed to #{opt_bin}/voxtype.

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
