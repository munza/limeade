class Limeade < Formula
  desc "Command-line tool for Colima, for people, scripts and AI agents"
  homepage "https://github.com/munza/limeade"
  url "https://github.com/munza/limeade/releases/download/v0.1.1/limeade-0.1.1-aarch64-apple-darwin.tar.gz"
  sha256 "e0fedbc529deb9a96dd97562f9a758f84f8d977702cf9edae556971cb7eed3bb"
  license "Apache-2.0"

  depends_on arch: :arm64
  depends_on macos: :sonoma

  def install
    bin.install "limeade"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/limeade --version")
  end
end
