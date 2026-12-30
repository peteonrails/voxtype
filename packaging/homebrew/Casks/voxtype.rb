cask "voxtype" do
  version "2.0.0"
  sha256 "22cd4f067b90e1a8e88fc41c04d28a6bf4501fc8e2dbbe0eefa658a0f6685a22"

  url "https://github.com/peteonrails/voxtype/releases/download/v#{version}/voxtype-#{version}-macos-universal.dmg"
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
            quit:      "io.voxtype.daemon",
            delete:    "~/Library/LaunchAgents/io.voxtype.daemon.plist"

  zap trash: [
    "~/.config/voxtype",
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

    Because the DMG is ad-hoc signed and not yet notarized, if macOS reports
    that Voxtype is blocked or damaged, clear the quarantine attribute:
      xattr -dr com.apple.quarantine /Applications/Voxtype.app
    or open System Settings > Privacy & Security > "Open Anyway".
  EOS
end
