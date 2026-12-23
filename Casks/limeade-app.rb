cask "limeade-app" do
  version "0.1.0"
  sha256 "6b9ff074d72d400fdfdc3fcdbc37bbd1dc3050f0bcee0ffffedaf6060281c39e"

  url "https://github.com/munza/limeade/releases/download/v#{version}/Limeade-#{version}.zip"
  name "Limeade"
  desc "Desktop app for Colima"
  homepage "https://github.com/munza/limeade"

  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "Limeade.app"
  binary "#{appdir}/Limeade.app/Contents/Resources/limeade-app"

  zap trash: "~/.config/limeade"

  caveats <<~EOS
    Limeade is not signed with an Apple certificate, so macOS blocks it the first time.
    Open it once, then choose Open Anyway in System Settings, Privacy & Security.
  EOS
end
