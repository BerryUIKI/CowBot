#!/usr/bin/env bash
# Build site/ from its content sources and publish it to the gh-pages branch
# that GitHub Pages serves. Usage: bash site/publish.sh [--dry-run]
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"

branch=gh-pages
remote=origin
out="$root/tmp/gh-pages"

node site/build.mjs --out "$out"

if [[ "${1:-}" == "--dry-run" ]]; then
  echo "Assembled $out (not pushed)"
  exit 0
fi

git -C "$out" init -q -b "$branch"
git -C "$out" add -A
git -C "$out" -c user.name="$(git config user.name)" -c user.email="$(git config user.email)" \
  commit -q -m "Publish site from $(git rev-parse --short HEAD)"

# The branch is rebuilt whole from the sources on every publish, so nothing
# else lives in its history. This is the one place a force push is allowed —
# see docs/SITE.md.
git -C "$out" push -f "$(git remote get-url "$remote")" "$branch"
rm -rf "$out"
echo "Published to $remote/$branch"
