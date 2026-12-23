cask "limeade-app" do
  version "0.1.1"
  sha256 "2162db525958338b3caa855aa689c4b17b0be62a324ad2e9c7a800d6ceec4bea"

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
