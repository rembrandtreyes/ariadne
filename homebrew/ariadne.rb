# The version and checksums below are filled from a release's checksums.txt
# by scripts/release/update_formula.py. Until the first release is tagged
# they are placeholders, and this formula installs nothing.
class Ariadne < Formula
  desc "Call graph of your repository for coding agents, as one local binary"
  homepage "https://github.com/rembrandtreyes/ariadne"
  version "0.1.0"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/rembrandtreyes/ariadne/releases/download/v#{version}/ariadne-aarch64-apple-darwin.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    else
      url "https://github.com/rembrandtreyes/ariadne/releases/download/v#{version}/ariadne-x86_64-apple-darwin.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/rembrandtreyes/ariadne/releases/download/v#{version}/ariadne-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    else
      url "https://github.com/rembrandtreyes/ariadne/releases/download/v#{version}/ariadne-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  def install
    bin.install "ariadne"
  end

  test do
    assert_match "ariadne", shell_output("#{bin}/ariadne --version")
  end
end
