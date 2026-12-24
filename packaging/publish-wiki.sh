#!/bin/bash
# Copies the user guide in docs/wiki to the project's GitHub wiki.
#
# GitHub only creates the wiki's storage once its first page has been made on
# the website (Wiki tab › "Create the first page" › "Save page"). After that,
# run this from the app folder:  bash packaging/publish-wiki.sh
#
# The wiki is then the live copy. If pages were edited on GitHub, copy them
# back into docs/wiki first, or this overwrites those edits.
set -euo pipefail
cd "$(dirname "$0")/.."
src="$PWD/docs/wiki"
repo="https://github.com/rjauk/disc-harbor.wiki.git"
work="$(mktemp -d)"
if ! git clone -q "$repo" "$work/wiki"; then
    echo "The wiki doesn't exist yet: open the Wiki tab on GitHub, press" >&2
    echo "\"Create the first page\", then \"Save page\", and run this again." >&2
    exit 1
fi
cd "$work/wiki"
git config user.name "$(git -C "$src" config user.name)"
git config user.email "$(git -C "$src" config user.email)"
cp -r "$src"/. .
rm -f README.txt  # the note about this folder, not a wiki page
git add -A
if git diff --cached --quiet; then
    echo "The wiki already matches docs/wiki."
    exit 0
fi
git commit -q -m "Update the user guide from docs/wiki"
git push -q origin HEAD
echo "Published: https://github.com/rjauk/disc-harbor/wiki"
