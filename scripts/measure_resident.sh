#!/usr/bin/env bash
# RAM of the overlay folded, unfolded, unloaded and resumed, on Linux/X11.
# Needs Xvfb (xvfb-run), Mesa and xdotool. Reuses BIN if set.
#
#   scripts/measure_resident.sh
#   BIN=/path/overlay-anything scripts/measure_resident.sh
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -z "${BIN:-}" ]; then
  cargo build --release -p oa-overlay
  BIN=${CARGO_TARGET_DIR:-target}/release/overlay-anything
fi

# The inner script expands its own variables.
# shellcheck disable=SC2016
xvfb-run -a -s "-screen 0 1920x1080x24" bash -c '
  bin=$1
  OA_TRACE=1 "$bin" --unload-after 2 & pid=$!
  # Give the UI time to close before Xvfb goes away.
  trap "kill $pid 2>/dev/null; sleep 1" EXIT
  mem() {
    printf "%-28s" "$1"
    for p in $pid $(pgrep -P $pid || true); do
      awk -v p=$p "/^VmRSS/{r=\$2} /^RssAnon/{a=\$2} END{printf \" pid %s rss %.1f MB (own heap %.1f)\", p, r/1000, a/1000}" /proc/$p/status
    done
    echo
  }
  ticks() { awk "{print \$14+\$15}" /proc/$pid/stat; }
  sleep 1.5; mem "unfolded"
  xdotool mousemove 100 900 key ctrl+shift+space; sleep 1; mem "folded, UI still loaded"
  sleep 3; mem "folded, UI unloaded"
  a=$(ticks); sleep 10; echo "CPU ticks in 10 s unloaded: $(($(ticks) - a))"
  xdotool key ctrl+shift+space; sleep 1.5; mem "unfolded again"
' _ "$BIN"
