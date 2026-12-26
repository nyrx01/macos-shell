#!/usr/bin/env bash
# One-time, opt-in migration. Stop both daemons and settings windows first.
set -euo pipefail
umask 077
[[ $EUID != 0 ]] || { echo 'Run as your regular user.' >&2; exit 1; }
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
new=macos-shell
old=${1:-}
if [[ -z $old ]]; then
    # Read the actual package name from the last release before the rename.
    old=$(git -C "$repo" show v0.1.0:Cargo.toml 2>/dev/null |
        sed -nE 's/^name = "([a-z0-9_-]+)"$/\1/p' || true)
fi
if (( $# > 1 )) || [[ ! $old =~ ^[a-z0-9]+-shell$ || $old == "$new" ]]; then
    echo 'Usage: bash scripts/migrate-name.sh [PREVIOUS_PACKAGE_NAME]' >&2
    echo 'Automatic detection requires the v0.1.0 tag in your checkout.' >&2
    exit 2
fi
config=${XDG_CONFIG_HOME:-$HOME/.config}
data=${XDG_DATA_HOME:-$HOME/.local/share}
state=${XDG_STATE_HOME:-}
[[ $state == /* ]] || state="$HOME/.local/state"
main=${HKS_NIRI_CONFIG:-${NIRI_CONFIG:-$config/niri/config.kdl}}
[[ $config == /* && $data == /* && $main == /* ]] || {
    echo 'Use absolute XDG and Niri paths.' >&2
    exit 1
}
niri=$(dirname -- "$main")
copy_new() {
    local src=$1 dest=$2
    [[ -e $src ]] || return 0
    if [[ -e $dest || -L $dest ]]; then
        printf 'Kept existing %s\n' "$dest"
        return
    fi
    if [[ -L $src || -L $(dirname -- "$dest") ]]; then
        printf 'Check symlink manually: %s -> %s\n' "$src" "$dest" >&2
        return 1
    fi
    mkdir -p -- "$(dirname -- "$dest")"
    cp -aTn -- "$src" "$dest"
    printf 'Copied %s\n' "$dest"
}
copy_new "$config/$old/config.toml" "$config/$new/config.toml"
copy_new "$data/$old/install-profile" "$data/$new/install-profile"
copy_new "$data/$old/wallpapers" "$data/$new/wallpapers"
copy_new "$config/$old/wallpaper-history.txt" "$config/$new/wallpaper-history.txt"
copy_new "$state/$old" "$state/$new"

# Preserve managed optics under the new namespaces. Never edit config.kdl.
for suffix in system-glass glass-lab
do
    src="$niri/$old-$suffix.kdl"
    dest="$niri/$new-$suffix.kdl"
    [[ -f $src && ! -L $src && ! -e $dest && ! -L $dest ]] || continue
    head -n 1 "$src" | grep -Fq "// Managed by $old:" || continue
    (set -o noclobber; sed "s/$old/$new/g" "$src" > "$dest")
    printf 'Prepared %s\n' "$dest"
done
printf 'Install with bash install.sh, then update Niri commands, rules and includes from %s to %s.\n' "$old" "$new"
printf 'No originals were removed. The compositor config was left unchanged: %s\n' "$main"
