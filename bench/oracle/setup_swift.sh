#!/usr/bin/env bash
# Unpack a Swift 5.10.1 toolchain for the oracle harness, without installing
# anything system-wide.
#
# Usage: bench/oracle/setup_swift.sh
#
# For Ubuntu 24.04 on x86_64. The packages are the Ubuntu archive's own
# builds of Swift; each download is checked against its sha256 before it is
# unpacked into bench/oracle/.cache/tools/swift. `swift_index.py` finds the
# compiler there, or under $SWIFT_TOOLCHAIN.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${SWIFT_TOOLCHAIN:-$HERE/.cache/tools/swift}"
POOL="https://archive.ubuntu.com/ubuntu/pool"

if [ -x "$PREFIX/usr/bin/swiftc" ]; then
    echo "Swift toolchain already at $PREFIX"
    exit 0
fi

mkdir -p "$PREFIX/debs"
cd "$PREFIX"
fetch() {
    [ -f "debs/$(basename "$1")" ] || curl -fL --retry 3 -o "debs/$(basename "$1")" "$POOL/$1"
}
fetch universe/s/swiftlang/swiftlang_5.10.1-2_amd64.deb
fetch universe/s/swiftlang/libswiftlang_5.10.1-2_amd64.deb
fetch universe/s/swiftlang/swiftlang-dev_5.10.1-2_all.deb
fetch main/i/icu/libicu76_76.1-1ubuntu2_amd64.deb
sha256sum -c <<'SUMS'
bb19d5d107d5793f3ebd0dbfdde5d1638f916fa9ad580f1cb19b30d794095cbc  debs/swiftlang_5.10.1-2_amd64.deb
ac3ffe4feae1dcbaae39b20f49222a643e10c3b5c75a0e171a89ff7c86ec3564  debs/libswiftlang_5.10.1-2_amd64.deb
f121604620761da549a9a8f76596f5948696d48953963d07f110d881d5e7878a  debs/swiftlang-dev_5.10.1-2_all.deb
c289a52f92c9ab2a1783b6b5757c928bff228671f20473275a426798446a4ce1  debs/libicu76_76.1-1ubuntu2_amd64.deb
SUMS
for deb in debs/*.deb; do
    dpkg-deb -x "$deb" .
done
echo "Swift toolchain unpacked at $PREFIX"
