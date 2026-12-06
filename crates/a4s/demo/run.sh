#!/bin/sh
# Runs the release binary with isolated HOME/state so the GIF never
# touches real ~/.local/state/a4s or a repo .a4s/.
ROOT="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$ROOT/../.." && pwd)"
DEMO_HOME="$ROOT/.demo-home"
# Must be outside the t7s git tree or a4s adopts the repo and loads its sessions.
# Fixed /tmp path (not $TMPDIR) so the sessions DIR column stays short in the GIF.
WORK="/tmp/a4s-demo-work"
mkdir -p "$DEMO_HOME/state" "$WORK"
# Predictable prompt inside agent PTYs (bash reads ~/.bashrc when interactive).
printf '%s\n' "PS1='a4s \$ '" >"$DEMO_HOME/.bashrc"
export HOME="$DEMO_HOME"
export XDG_STATE_HOME="$DEMO_HOME/state"
export SHELL=/bin/bash
cd "$WORK" || exit 1
exec "$REPO_ROOT/target/release/a4s" "$@"
