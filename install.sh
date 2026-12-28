#!/bin/sh
# Installs the termite viewer from its latest release.
#
#   TERMITE_BIN      where to put it (default ~/.local/bin)
#   TERMITE_VERSION  a tag such as v0.3.0 (default: the latest release)
set -eu

bin="${TERMITE_BIN:-$HOME/.local/bin}"
releases=https://github.com/blairjordan/termite/releases

fail() {
    echo "termite: $1" >&2
    exit 1
}

case "$(uname -s)" in
    Linux) system=unknown-linux-musl ;;
    Darwin) system=apple-darwin ;;
    *) fail "no build for $(uname -s) here: see $releases" ;;
esac
case "$(uname -m)" in
    x86_64 | amd64) machine=x86_64 ;;
    arm64 | aarch64) machine=aarch64 ;;
    *) fail "no build for $(uname -m): build it with cargo install --git https://github.com/blairjordan/termite" ;;
esac

if [ -n "${TERMITE_VERSION:-}" ]; then
    from="$releases/download/$TERMITE_VERSION"
else
    from="$releases/latest/download"
fi
archive="termite-$machine-$system.tar.gz"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl -fsSL "$from/$archive" -o "$work/$archive" || fail "cannot download $from/$archive"
curl -fsSL "$from/$archive.sha256" -o "$work/$archive.sha256" || fail "cannot download the checksum"
(
    cd "$work"
    if command -v sha256sum >/dev/null; then
        sha256sum -c "$archive.sha256"
    else
        shasum -a 256 -c "$archive.sha256"
    fi
) >/dev/null || fail "the download does not match its checksum"

tar -xzf "$work/$archive" -C "$work" termite
mkdir -p "$bin"
# Moved into place, so that a viewer that is open keeps running.
cp "$work/termite" "$bin/.termite.new"
chmod 755 "$bin/.termite.new"
mv "$bin/.termite.new" "$bin/termite"
echo "Installed $("$bin/termite" --version) in $bin"

found="$(command -v termite || true)"
if [ -z "$found" ]; then
    echo "Add $bin to your PATH to run it."
elif [ "$found" != "$bin/termite" ]; then
    echo "Your PATH finds another one first: $found"
fi
