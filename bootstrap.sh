#!/usr/bin/env bash
set -euo pipefail
url=${HKS_REPO_URL:-https://github.com/nyrx01/macos-shell.git}
dest=${HKS_DEST:-$HOME/macos-shell}
tag=${HKS_RELEASE_TAG:-}
if ! command -v git >/dev/null; then
    echo 'Install git using your package manager and run again.' >&2
    exit 1
fi
# Bootstrap only published releases; never silently install the default branch.
if [[ -z $tag || $tag == v0.1.0 ]]; then
    echo 'v0.1.0 predates the rename. Use the main installation in INSTALL.md or set HKS_RELEASE_TAG to a later published release.' >&2
    exit 2
fi
git check-ref-format "refs/tags/$tag" || exit 2
if ! git ls-remote --exit-code --tags "$url" "refs/tags/$tag" >/dev/null; then
    printf 'Release %s is unavailable. Use the documented development install instead.\n' "$tag" >&2
    exit 1
fi
if [[ -d "$dest/.git" ]]; then
    if [[ -n $(git -C "$dest" status --porcelain) ]]; then
        echo 'Existing checkout has local changes. Refusing to modify it.' >&2
        exit 1
    fi
    git -C "$dest" fetch --no-tags "$url" "refs/tags/$tag:refs/tags/$tag"
    if [[ $(git -C "$dest" rev-parse HEAD) != $(git -C "$dest" rev-parse "refs/tags/$tag^{commit}") ]]; then
        printf 'Existing checkout is not at %s. Select the release manually or use a new HKS_DEST.\n' "$tag" >&2
        exit 1
    fi
else
    git clone --branch "$tag" --single-branch -- "$url" "$dest"
fi
if ! grep -Fxq 'name = "macos-shell"' "$dest/Cargo.toml"; then
    echo 'The selected tag does not build macos-shell.' >&2
    exit 1
fi
exec bash "$dest/install.sh" "$@"
