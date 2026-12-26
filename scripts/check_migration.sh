#!/usr/bin/env bash
# Test the rename in a private home without a live desktop or a full Git clone.
set -euo pipefail
cd "$(dirname -- "${BASH_SOURCE[0]}")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work" XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data"
export XDG_STATE_HOME="$work/state" HKS_NIRI_CONFIG="$work/niri/config.kdl"
old=previous-shell
new=macos-shell
mkdir -p "$work/config/$old" "$work/state/$old" "$work/data/$old/wallpapers" "$work/niri"
echo '[glass]' > "$work/config/$old/config.toml"
echo 'launcher' > "$work/data/$old/install-profile"
echo 'image' > "$work/data/$old/wallpapers/example.png"
echo 'history' > "$work/state/$old/recent-apps"
echo "include \"$old-system-glass.kdl\"" > "$HKS_NIRI_CONFIG"
profile="$work/niri/$old-system-glass.kdl"
printf '// Managed by %s: system glass style\nmatch namespace="^%s-hotbar$"\n' "$old" "$old" > "$profile"
echo 'custom' > "$work/niri/$old-glass-lab.kdl"

bash scripts/migrate-name.sh "$old"
cmp "$work/config/$old/config.toml" "$work/config/$new/config.toml"
cmp "$work/data/$old/install-profile" "$work/data/$new/install-profile"
cmp "$work/data/$old/wallpapers/example.png" "$work/data/$new/wallpapers/example.png"
cmp "$work/state/$old/recent-apps" "$work/state/$new/recent-apps"
grep -Fxq "include \"$old-system-glass.kdl\"" "$HKS_NIRI_CONFIG"
grep -Fq "$old-hotbar" "$profile"
grep -Fq "$new-hotbar" "$work/niri/$new-system-glass.kdl"
test ! -e "$work/niri/$new-glass-lab.kdl"

echo 'new config' > "$work/config/$new/config.toml"
echo 'new state' > "$work/state/$new/recent-apps"
echo 'new profile' > "$work/niri/$new-system-glass.kdl"
bash scripts/migrate-name.sh "$old"
grep -Fxq 'new config' "$work/config/$new/config.toml"
grep -Fxq 'new state' "$work/state/$new/recent-apps"
grep -Fxq 'new profile' "$work/niri/$new-system-glass.kdl"
if bash scripts/migrate-name.sh ../escape-shell 2>/dev/null; then exit 1; fi
echo 'Verified migration and preservation of existing data'
