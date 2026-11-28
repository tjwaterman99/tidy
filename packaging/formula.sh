#!/bin/sh
# Prints the Homebrew formula for a release.
#
#   packaging/formula.sh <version> <dir holding the release's .sha256 files>
#
# The release workflow runs this and pushes the result to the tap,
# https://github.com/tjwaterman99/homebrew-tap, as Formula/tidy.rb.
set -eu

version="$1"
dist="$2"
base="https://github.com/tjwaterman99/tidy/releases/download/v$version"

sha() {
  file="$dist/tidy-$version-$1.tar.gz.sha256"
  [ -f "$file" ] || { echo "missing $file" >&2; exit 1; }
  cut -d' ' -f1 "$file"
}

cat <<FORMULA
class Tidy < Formula
  desc "Keeps your home directory free of stray files, nightly"
  homepage "https://github.com/tjwaterman99/tidy"
  version "$version"
  license "MIT"

  on_macos do
    on_arm do
      url "$base/tidy-$version-aarch64-apple-darwin.tar.gz"
      sha256 "$(sha aarch64-apple-darwin)"
    end
    on_intel do
      url "$base/tidy-$version-x86_64-apple-darwin.tar.gz"
      sha256 "$(sha x86_64-apple-darwin)"
    end
  end

  on_linux do
    on_arm do
      url "$base/tidy-$version-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "$(sha aarch64-unknown-linux-gnu)"
    end
    on_intel do
      url "$base/tidy-$version-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "$(sha x86_64-unknown-linux-gnu)"
    end
  end

  def install
    bin.install "tidy"
  end

  # One run a night at 03:00. launchd runs a missed time on wake from sleep,
  # not after the machine was off. run_at_load false: starting the service
  # does not run it straight away.
  service do
    run [opt_bin/"tidy", "run"]
    run_type :cron
    cron "0 3 * * *"
    run_at_load false
    log_path var/"log/tidy.log"
    error_log_path var/"log/tidy.log"
    environment_variables PATH: std_service_path_env
  end

  def caveats
    <<~EOS
      tidy starts in report mode: it logs what it would move and changes nothing.
        tidy init               # writes ~/.config/tidy/config.toml
        tidy run --dry-run      # preview
        brew services start tidy
      Set mode = "move" in the config when the reports look right.
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/tidy --version")
  end
end
FORMULA
