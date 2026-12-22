class Limeade < Formula
  desc "Desktop app and command-line tool for Colima"
  homepage "@HOMEPAGE@"
  url "@URL@"
  version "@VERSION@"
  sha256 "@SHA256@"

  depends_on "rust" => :build
  depends_on arch: :arm64
  depends_on :macos

  def install
    system "cargo", "build", "--release", "--locked", "-p", "limeade", "-p", "limeade-app"
    bin.install "target/release/limeade"
    app = prefix/"Limeade.app"
    system "packaging/bundle.sh", "target/release/limeade-app", version.to_s, app
    system "/usr/bin/codesign", "--force", "--sign", "-", app
    # Not a link: macOS finds the icon and the name from the real path of the program.
    bin.write_exec_script app/"Contents/MacOS/limeade-app"
  end

  def caveats
    <<~EOS
      To have Limeade in Applications:
        ln -sfn #{opt_prefix}/Limeade.app /Applications/Limeade.app
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/limeade --version")
  end
end
