#!/usr/bin/env bash
# Put a release's filled formula into the Homebrew tap.
#
#     scripts/release/update_tap.sh 0.2.0 checksums.txt https://github.com/OWNER/homebrew-ariadne.git
#
# Fills homebrew/ariadne.rb from the release's checksums.txt, writes it to the
# tap's Formula/ariadne.rb, and commits and pushes it if it changed. The tap is
# the repository `brew install OWNER/ariadne/ariadne` reads. The release
# workflow runs this after each release; the URL carries its token.
set -euo pipefail

version="$1"
checksums="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
tap_url="$3"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

python3 "$here/update_formula.py" "$version" "$checksums" --output "$work/ariadne.rb"
if grep -q '0000000000000000' "$work/ariadne.rb"; then
    echo "the formula still has a placeholder checksum" >&2
    exit 1
fi

git clone --quiet "$tap_url" "$work/tap"
cd "$work/tap"
# An empty tap has no branch yet: start main.
git rev-parse --verify --quiet HEAD >/dev/null || git checkout --quiet -b main
mkdir -p Formula
cp "$work/ariadne.rb" Formula/ariadne.rb
git add Formula/ariadne.rb
if git diff --cached --quiet; then
    echo "the tap already has ariadne $version"
    exit 0
fi
git commit --quiet -m "ariadne $version"
git push --quiet origin HEAD
echo "the tap now has ariadne $version"
