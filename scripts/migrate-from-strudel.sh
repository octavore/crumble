#!/usr/bin/env bash
# migrate-from-strudel.sh - Rename strudel files and directories to crumble names.
#
# Usage: migrate-from-strudel.sh [-n] [project_dir...]
#
#   -n           print the actions without asking or making them
#   project_dir  project to migrate, default is the current directory
#
# Every action asks for confirmation first. The script requires a terminal.
#
# Per project:
#   strudel.toml -> crumble.toml
#   .strudel/    -> .crumble/
#
# Once per user:
#   ~/.config/strudel/                              -> ~/.config/crumble/
#   ~/.local/share/strudel/                         -> ~/.local/share/crumble/
#
# The dev keychain ~/.local/share/strudel/strudel-dev.keychain-db is deleted
# with `security delete-keychain`, which also removes it from the user keychain
# search list. Its password changed in v0.9.0, so a renamed file would not
# unlock. crumble creates a new keychain after `crumble login`.
#
# It also deletes session.json, dev-cert.der, and dev-key.pem from
# ~/.local/share/strudel/, since crumble does not read them.
#
# Existing destinations are never overwritten. Config key changes are not
# handled.
set -euo pipefail

DRY_RUN=0
if [[ "${1:-}" == "-n" ]]; then
    DRY_RUN=1
    shift
fi
PROJECTS=("$@")
[[ ${#PROJECTS[@]} -gt 0 ]] || PROJECTS=(.)

if (( ! DRY_RUN )) && [[ ! -t 0 ]]; then
    echo "error: confirmation requires a terminal (use -n to preview)"
    exit 1
fi

SKIPPED=()
FOUND=0

# Record a skipped step for the summary at the end.
skip() {
    echo "skipped: $1"
    SKIPPED+=("$1")
}

# Ask a yes/no question. Anything other than y or yes declines.
confirm() {
    local answer
    read -r -p "$1 [y/N] " answer
    [[ "$answer" == "y" || "$answer" == "yes" ]]
}

move() {
    local from="$1" to="$2"
    [[ -e "$from" ]] || return 0
    FOUND=1
    if [[ -e "$to" ]]; then
        skip "move ${from} (${to} already exists)"
        return 0
    fi
    if (( DRY_RUN )); then
        echo "move: ${from} -> ${to}"
    elif confirm "Move ${from} -> ${to}?"; then
        mv "$from" "$to"
    else
        skip "move ${from} (declined)"
    fi
}

delete_keychain() {
    local keychain="$1"
    [[ -e "$keychain" ]] || return 0
    FOUND=1
    if (( DRY_RUN )); then
        echo "delete keychain: ${keychain}"
    elif confirm "Delete keychain ${keychain}? This cannot be undone."; then
        security delete-keychain "$keychain"
    else
        skip "delete keychain ${keychain} (declined)"
    fi
}

# Delete old files that crumble does not read. Run before the data directory
# is moved, so the files are found at the old path.
delete_stale_files() {
    local dir="$1" file present=()
    for file in session.json dev-cert.der dev-key.pem; do
        [[ -e "${dir}/${file}" ]] && present+=("${dir}/${file}")
    done
    [[ ${#present[@]} -gt 0 ]] || return 0
    FOUND=1
    if (( DRY_RUN )); then
        echo "delete: ${present[*]}"
    elif confirm "Delete ${present[*]}? crumble no longer reads them."; then
        rm -f "${present[@]}"
    else
        skip "delete ${present[*]} (declined)"
    fi
}

for project in "${PROJECTS[@]}"; do
    [[ -d "$project" ]] || { echo "error: ${project} is not a directory"; exit 1; }
    move "${project}/strudel.toml" "${project}/crumble.toml"
    move "${project}/.strudel" "${project}/.crumble"
done

OLD_DATA="${HOME}/.local/share/strudel"

move "${HOME}/.config/strudel" "${HOME}/.config/crumble"
delete_keychain "${OLD_DATA}/strudel-dev.keychain-db"
delete_stale_files "$OLD_DATA"
move "$OLD_DATA" "${HOME}/.local/share/crumble"

if (( ! FOUND )); then
    echo "Nothing to migrate: no strudel files found, so this looks already migrated."
    exit 0
fi

if [[ ${#SKIPPED[@]} -gt 0 ]]; then
    echo
    echo "Skipped steps, to finish by hand:"
    for step in "${SKIPPED[@]}"; do
        echo "  - ${step}"
    done
fi

cat <<'EOF'

Next steps:
  - Run `crumble login` to sign in again.
  - Delete the old `strudel` skill directory, then run `crumble skill install`.
  - In CI, switch to octavore/crumble-release-action and rename its
    `strudel-version` input to `crumble-version`.
EOF
