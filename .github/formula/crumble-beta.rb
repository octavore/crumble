class CrumbleBeta < Formula
  desc "Build, sign, notarize, and package macOS Swift apps (pre-release channel)."
  homepage "https://github.com/octavore/crumble"
  version "__VERSION__"
  license "Apache-2.0"

  conflicts_with "crumble", because: "crumble-beta installs the same binaries as crumble"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/octavore/crumble/releases/download/v__VERSION__/__ARCHIVE__"
      sha256 "__SHA256__"
    elsif Hardware::CPU.intel?
      odie "crumble is not supported on Intel macs"
    end
  end

  def install
    bin.install "crumble"
  end

  test do
    system bin/"crumble", "--help"
  end
end
