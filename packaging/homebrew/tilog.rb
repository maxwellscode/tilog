# Homebrew formula for the tap maxwellscode/homebrew-tap (Formula/tilog.rb there).
# scripts/fill-packaging.sh <version> fills in the version and the checksums from a release.
class Tilog < Formula
  desc "Small, fast, read-only terminal viewer for live and production logs"
  homepage "https://maxwellscode.github.io/tilog/"
  version "@VERSION@"
  license "MIT"

  base = "https://github.com/maxwellscode/tilog/releases/download/v#{version}/tilog-#{version}"
  on_macos do
    on_arm do
      url "#{base}-aarch64-apple-darwin.tar.gz"
      sha256 "@SHA_aarch64-apple-darwin@"
    end
    on_intel do
      url "#{base}-x86_64-apple-darwin.tar.gz"
      sha256 "@SHA_x86_64-apple-darwin@"
    end
  end
  on_linux do
    on_arm do
      url "#{base}-aarch64-unknown-linux-musl.tar.gz"
      sha256 "@SHA_aarch64-unknown-linux-musl@"
    end
    on_intel do
      url "#{base}-x86_64-unknown-linux-musl.tar.gz"
      sha256 "@SHA_x86_64-unknown-linux-musl@"
    end
  end

  def install
    bin.install "tilog"
    man1.install "man/tilog.1"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/tilog --version")
  end
end
