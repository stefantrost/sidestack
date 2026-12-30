#!/bin/bash
# Runs the app for a trial, away from the user's settings, projects and agents.
#
#   scripts/try.sh FOLDER [OPTIONS OF THE APP]
#
# FOLDER is the home folder of the trial and stays for the next one. A new one gets a copy of this project in `code/`: put
# others beside it. Agents and `open` are stand-ins that note in FOLDER/calls how they were called. SIDESTACK_GITHUB is
# passed on.
#
# The trial has a tmux of its own, and at the end only that one is stopped. Never do that by hand: agents run in the user's
# tmux, where the variable TMUX counts more than TMUX_TMPDIR. `tmux kill-server` then ends all that the user has open.
set -euo pipefail

if [ $# -eq 0 ]; then
    sed -n '2,8s/^# \{0,1\}//p' "$0"
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd -P)
if [ -d "$1" ] && [ -n "$(ls -A "$1")" ] && [ ! -f "$1/.sidestack-trial" ]; then
    echo "try.sh: $1 is no folder of a trial. Name a new one." >&2
    exit 1
fi
mkdir -p "$1"
home=$(cd "$1" && pwd -P)
shift

program() {
    printf '#!/bin/sh\n%s\n' "$2" >"$home/.local/bin/$1"
    chmod +x "$home/.local/bin/$1"
}

if [ ! -f "$home/.sidestack-trial" ]; then
    mkdir -p "$home/.local/bin" "$home/.config/sidestack" "$home/code"
    echo '{"folders": ["~/code"]}' >"$home/.config/sidestack/config.json"
    # Without the user's agents in the list.
    program ps 'exit 0'
    for name in open omp claude opencode pi hermes; do
        # shellcheck disable=SC2016
        program "$name" 'echo "$(basename "$0") $* in $PWD" | tee -a "$HOME/calls"'
    done
    echo "PATH=\$HOME/.local/bin:\$PATH PS1='\$ '" >"$home/.zshrc"
    git clone -q "$root" "$home/code/sidestack"
    touch "$home/.sidestack-trial"
fi

(cd "$root" && cargo build -q -p sidestack-app 2>&1 | { grep -E '^error|^ +-->' || true; })

tmux=$(command -v tmux || echo /opt/homebrew/bin/tmux)
# Short, as the path of a socket can only have about 100 characters.
sockets=$(mktemp -d /tmp/sidestack-try.XXXXXX)
stop() {
    # Named by its socket, which counts more than TMUX.
    "$tmux" -S "$sockets/tmux-$(id -u)/default" kill-server 2>/dev/null || true
    rm -rf "$sockets"
}
trap stop EXIT

env -i HOME="$home" USER="$(id -un)" SHELL=/bin/zsh LANG=en_US.UTF-8 TMUX_TMPDIR="$sockets" \
    PATH="$home/.local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$(dirname "$tmux")" \
    ${SIDESTACK_GITHUB:+SIDESTACK_GITHUB="$SIDESTACK_GITHUB"} \
    "$root/target/debug/sidestack-app" "$@"
