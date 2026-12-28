class Voxtype < Formula
  desc "Push-to-talk voice-to-text for Linux and macOS"
  homepage "https://voxtype.io"
  version "1.4.5"
  license "MIT"
  head "https://github.com/peteonrails/voxtype.git", branch: "main"

  conflicts_with "voxtype-rc", because: "both install the voxtype binary"

  on_linux do
    on_intel do
      url "https://github.com/peteonrails/voxtype/releases/download/v1.4.5/voxtype-1.4.5-linux-x86_64-avx2"
      sha256 "35f3b942da26d7e4f0b2a069fae5a74de2ccff8571678205994f951f64c3ce0c"
    end

    on_arm do
      url "https://github.com/peteonrails/voxtype/releases/download/v1.4.5/voxtype-1.4.5-linux-aarch64-cpu"
      sha256 "a36b8b515b3fe95aa0f08bfbb9e13bc1e55e356e82556ad6061fcdb49f974160"
    end

    depends_on "alsa-lib"
  end

  on_macos do
    url "https://github.com/peteonrails/voxtype/archive/refs/tags/v1.4.5.tar.gz"
    sha256 "c76f2032f0a7af089a52ba966b91667297552f61eaf07b49e19ba30a09627e4d"

    depends_on "cmake" => :build
    depends_on "pkg-config" => :build
    depends_on "rust" => :build
  end

  def install
    if OS.linux?
      binary = Hardware::CPU.arm? ? "voxtype-1.4.5-linux-aarch64-cpu" : "voxtype-1.4.5-linux-x86_64-avx2"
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
        Voxtype stable (#{version}) installed.
        To test 2.0 release candidates instead, install `peteonrails/voxtype/voxtype-rc`.

        Get started:
          1. Download a speech model:
               voxtype setup --download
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
