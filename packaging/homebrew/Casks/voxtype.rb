cask "voxtype" do
  version "0.6.0-rc1"
  sha256 "791963b523e84c3569cae2e64fae02bb782e9ce1bf0f244b8f45a8149ad80dd8"

  url "file:///Users/pete/workspace/voxtype/releases/0.6.0-rc1/Voxtype-0.6.0-rc1-macos-arm64.dmg"
  name "Voxtype"
  desc "Push-to-talk voice-to-text for macOS"
  homepage "https://voxtype.io"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: :ventura
  depends_on formula: "terminal-notifier"

  app "Voxtype.app"
  binary "#{appdir}/Voxtype.app/Contents/MacOS/voxtype-bin", target: "voxtype"

  uninstall launchctl: "io.voxtype.daemon",
            quit:      "io.voxtype.app",
            delete:    "~/Library/LaunchAgents/io.voxtype.daemon.plist"

  zap trash: [
    "~/Library/Application Support/voxtype",
    "~/Library/LaunchAgents/io.voxtype.daemon.plist",
    "~/Library/Logs/voxtype",
  ]

  caveats <<~EOS
    Open Voxtype to get started:
      open /Applications/Voxtype.app

    Grant Microphone and Input Monitoring / Accessibility permissions when prompted.
    To start the daemon automatically at login:
      voxtype setup launchd

    Voxtype downloads no speech model at install. On first start it asks in
    a dialog whether to download one or use the cloud, or from Terminal:
      voxtype setup first-run              # see the recommended model for this Mac
      voxtype setup first-run --download   # download it and dictate on this Mac
      voxtype configure                    # or pick a cloud engine instead

    Once permissions are granted and a model or cloud engine is set up,
    hold Right Option to record.

    If prompted "Voxtype was blocked", go to:
      System Settings > Privacy & Security > click "Open Anyway"
  EOS
end
