#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
    printf 'Arbor.app can only be installed on macOS.\n' >&2
    exit 1
fi

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

applications="${HOME:?}/Applications"
bin_dir="$HOME/.local/bin"
app="$applications/Arbor.app"
launcher="$bin_dir/arbor"
launcher_target="$app/Contents/Resources/arbor"
bundle_id=com.ltoddy.arbor

if [[ -L "$app" ]] || { [[ -e "$app" ]] &&
    [[ "$(/usr/bin/plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist" 2>/dev/null)" != "$bundle_id" ]]; }; then
    printf 'Refusing to replace an unrelated app at %s\n' "$app" >&2
    exit 1
fi
if [[ -e "$launcher" || -L "$launcher" ]]; then
    if [[ ! -L "$launcher" || "$(readlink "$launcher")" != "$launcher_target" ]]; then
        printf 'Refusing to replace an existing command at %s\n' "$launcher" >&2
        exit 1
    fi
fi

mkdir -p "$applications" "$bin_dir"
staging="$(mktemp -d "$applications/.arbor-install.XXXXXX")"
bundle="$staging/Arbor.app"
backup="$staging/previous.app"
cleanup() {
    if [[ -d "$backup" && ! -e "$app" && ! -L "$app" ]]; then
        mv "$backup" "$app" || return
    fi
    rm -rf "$staging"
}
trap cleanup EXIT

version="$(cargo metadata --no-deps --format-version 1 | /usr/bin/plutil -extract packages.0.version raw -)"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
cargo build -Z unstable-options --release --bin arbor --artifact-dir "$staging/artifacts"
/usr/bin/install -m 755 "$staging/artifacts/arbor" "$bundle/Contents/MacOS/arbor"
/usr/bin/install -m 755 packaging/macos/launcher.sh "$bundle/Contents/Resources/arbor"
plist="$bundle/Contents/Info.plist"
cp packaging/macos/Info.plist "$plist"
/usr/bin/plutil -insert CFBundleShortVersionString -string "$version" "$plist"
/usr/bin/plutil -insert CFBundleVersion -string "$version" "$plist"
/usr/bin/codesign --force --sign - "$bundle"
/usr/bin/codesign --verify --strict "$bundle"

if [[ -d "$app" ]]; then
    mv "$app" "$backup"
fi
mv "$bundle" "$app"
if [[ ! -L "$launcher" ]]; then
    ln -s "$launcher_target" "$launcher"
fi

lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
if [[ -x "$lsregister" ]]; then
    "$lsregister" -f "$app" || printf 'Launch Services registration failed.\n' >&2
fi
/usr/bin/mdimport -i "$app" || printf 'Spotlight indexing could not be requested.\n' >&2

printf 'Installed %s\nLaunch from Spotlight by searching for Arbor, or run:\n  open -a "%s"\n' "$app" "$app"
case ":$PATH:" in
    *":$bin_dir:"*) printf '  arbor\n' ;;
    *) printf '  "%s"\nAdd "%s" to PATH to run arbor by name.\n' "$launcher" "$bin_dir" ;;
esac
