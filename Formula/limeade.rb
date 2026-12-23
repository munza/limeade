class Limeade < Formula
  desc "Command-line tool for Colima, for people, scripts and AI agents"
  homepage "https://github.com/munza/limeade"
  url "https://github.com/munza/limeade.git",
      tag:      "v0.1.0",
      revision: "b6cb6e87170c7d955fbeea34b5519c9c627031ef"
  license "Apache-2.0"

  depends_on "rust" => :build
  depends_on arch: :arm64
  depends_on :macos

  def install
    system "cargo", "install", *std_cargo_args(path: "crates/cli")
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/limeade --version")
  end
end
