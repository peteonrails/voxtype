class Voxtype < Formula
  desc "Push-to-talk voice-to-text for Linux and macOS"
  homepage "https://voxtype.io"
  version "2.0.0-rc.3"
  license "MIT"
  head "https://github.com/peteonrails/voxtype.git", branch: "v2/single-binary"

  on_linux do
    on_intel do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0-rc.3/voxtype-2.0.0-rc.3-linux-x86_64"
      sha256 "4169e5e4d49e627ea7ff78cdde0b26fa68f562dc97ebd9cc9516972e32c06294"
    end

    on_arm do
      url "https://github.com/peteonrails/voxtype/releases/download/v2.0.0-rc.3/voxtype-2.0.0-rc.3-linux-aarch64"
      sha256 "9e7cab8213471a684d5ba717ca79573ed3f716ea9a5d3baf9121581ab2e5f145"
    end

    depends_on "alsa-lib"
  end

  on_macos do
    url "https://github.com/peteonrails/voxtype/archive/refs/tags/v2.0.0-rc.3.tar.gz"
    sha256 "8ab7bf74c533ff2f5bf6ae68ffdd019b08f889915e4f2538e86ba2aa83a816fc"

    depends_on "pkg-config" => :build
    depends_on "rust" => :build
  end

  def install
    if OS.linux?
      binary = Hardware::CPU.arm? ? "voxtype-2.0.0-rc.3-linux-aarch64" : "voxtype-2.0.0-rc.3-linux-x86_64"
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
          3. Start the daemon:
               voxtype daemon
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
