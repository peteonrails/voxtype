class Voxtype < Formula
  desc "Push-to-talk voice-to-text for Linux and macOS"
  homepage "https://voxtype.io"
  version "2.0.0-rc.4"
  license "MIT"
  head "https://github.com/peteonrails/voxtype.git", branch: "v2/single-binary"

  on_linux do
    on_intel do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0-rc.4/voxtype-2.0.0-rc.4-linux-x86_64"
      sha256 "f9b4b04e4b90cac35d06cd8fb2eb6d1a2a73918873f48f306b386ff948500256"
    end

    on_arm do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0-rc.4/voxtype-2.0.0-rc.4-linux-aarch64"
      sha256 "319bac6702fcfea35f78a7b79a0cd81df98fb949e8a00729b07f546cd9dc2230"
    end

    depends_on "alsa-lib"
  end

  on_macos do
    url "https://github.com/peteonrails/voxtype/archive/refs/tags/v2.0.0-rc.4.tar.gz"
    sha256 "5579908b380185548cf27785436cbd93b8de304f7dc9d188b19e5599d400bbe7"

    depends_on "pkg-config" => :build
    depends_on "rust" => :build
  end

  def install
    if OS.linux?
      binary = Hardware::CPU.arm? ? "voxtype-2.0.0-rc.4-linux-aarch64" : "voxtype-2.0.0-rc.4-linux-x86_64"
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
