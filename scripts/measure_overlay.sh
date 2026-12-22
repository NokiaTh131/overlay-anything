#!/usr/bin/env bash
# Reproduce the overlay's size / RAM / CPU / startup measurements on Linux.
#
# Needs: Xvfb (xvfb-run), Mesa (llvmpipe software GL; lavapipe for wgpu-Vulkan),
# libxkbcommon-x11 (winit loads it at runtime), optionally xdotool for the
# global-hotkey check.
#
#   scripts/measure_overlay.sh            # build release (glow + wgpu) and measure both
#   NO_BUILD=1 scripts/measure_overlay.sh # reuse existing binaries
#   OA_PACK=/path/pack.sqlite ...         # measure against a specific pack
#
# Without a real pack at data/stardew/stardew.pack.sqlite a synthetic one of
# similar size is generated (oa-overlay's ignored `write_synthetic_pack` test).
#
# NOTE: llvmpipe is a CPU rasterizer that maps LLVM (~90 MB of file-backed
# RSS) and keeps framebuffers in system RAM; numbers on a real GPU driver are
# different (usually lower RSS). Look at anon_kb for the app's own share.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
GLOW_DIR=${GLOW_TARGET_DIR:-/tmp/target-overlay}
WGPU_DIR=${WGPU_TARGET_DIR:-/tmp/target-overlay-wgpu}
XVFB=(xvfb-run -a -s "-screen 0 1920x1080x24")
RUNS=${RUNS:-5}

cd "$ROOT"
if [ -z "${NO_BUILD:-}" ]; then
  CARGO_TARGET_DIR="$GLOW_DIR" cargo build --release -p oa-overlay
  CARGO_TARGET_DIR="$WGPU_DIR" cargo build --release -p oa-overlay --no-default-features --features wgpu
fi

PACK=${OA_PACK:-$ROOT/data/stardew/stardew.pack.sqlite}
QUERIES=${OA_MEASURE_QUERIES:-abi,parsnip,pierre,wood,fish,spring}
if [ ! -f "$PACK" ]; then
  PACK=/tmp/oa-synthetic.pack.sqlite
  QUERIES=${OA_MEASURE_QUERIES:-gail,snip,erre,sam,ab,rot}
  echo "# no real pack; generating synthetic pack at $PACK"
  OA_SYNTH_PACK="$PACK" CARGO_TARGET_DIR="$GLOW_DIR" cargo test -q -p oa-overlay -- --ignored write_synthetic_pack >/dev/null
fi
echo "# pack: $PACK ($(stat -c %s "$PACK") bytes), queries: $QUERIES"
echo "# host: $(nproc) cores, $(uname -r)"

measure_backend() {
  local name=$1 bin=$2
  shift 2
  echo
  echo "## $name: $bin ($(stat -c %s "$bin") bytes)"

  echo "### cold start (time to first painted frame, $RUNS runs; includes Xvfb-side GL init, not Xvfb startup)"
  for _ in $(seq "$RUNS"); do
    env "$@" OA_EXIT_AFTER_FIRST_FRAME=1 OA_PACK="$PACK" "${XVFB[@]}" "$bin" 2>&1 | grep -E "^(first_frame_ms|renderer)=" | tr '\n' ' '
    echo
  done

  echo "### scripted run (--measure): visible idle -> type ${QUERIES} (one search per keystroke, open/close a card each) -> hide 10 s -> show"
  env "$@" OA_MEASURE_QUERIES="$QUERIES" "${XVFB[@]}" "$bin" --pack "$PACK" --measure 2>&1 | grep -vE "^(MESA|libEGL|ATTENTION)" || true

  if command -v xdotool >/dev/null; then
    echo "### global hotkey via XTest (no window manager under Xvfb, so keyboard focus is set with xdotool)"
    env "$@" OA_PACK="$PACK" "${XVFB[@]}" bash -c '
      bin=$1
      OA_TRACE=1 "$bin" --keep-loaded --start-hidden > /tmp/oa-hk.$$ 2>&1 & pid=$!
      sleep 2
      mapped() { xdotool search --onlyvisible --name overlay-anything 2>/dev/null | wc -l; }
      echo "start-hidden mapped=$(mapped) rss_kb=$(awk "/VmRSS/{print \$2}" /proc/$pid/status)"
      xdotool key ctrl+shift+space; sleep 1; echo "after hotkey #1 mapped=$(mapped)"
      w=$(xdotool search --name overlay-anything | head -1)
      xwininfo -id "$w" | awk "/Absolute upper-left X|Absolute upper-left Y/{printf \"%s \", \$0} END{print \"\"}"
      xdotool windowfocus "$w"; sleep 0.3
      xdotool type --delay 40 "${2%%,*}"; sleep 0.3; xdotool key Return; sleep 0.3
      xdotool key Escape; sleep 0.3; xdotool key Escape; sleep 1; echo "after Esc,Esc mapped=$(mapped)"
      xdotool key ctrl+shift+space; sleep 1; echo "after hotkey #2 mapped=$(mapped)"
      xdotool key ctrl+shift+space; sleep 1; echo "after hotkey #3 mapped=$(mapped)"
      a=$(awk "{print \$14+\$15}" /proc/$pid/stat); sleep 10; b=$(awk "{print \$14+\$15}" /proc/$pid/stat)
      echo "hidden 10 s: cpu_ticks=$((b-a)) rss_kb=$(awk "/VmRSS/{print \$2}" /proc/$pid/status) threads=$(awk "/Threads/{print \$2}" /proc/$pid/status)"
      kill $pid; wait $pid 2>/dev/null; grep -E "^(visibility|first_frame)" /tmp/oa-hk.$$ | tr "\n" " "; echo; rm -f /tmp/oa-hk.$$
    ' _ "$bin" "$QUERIES"
  fi
}

measure_backend glow "$GLOW_DIR/release/overlay-anything"
measure_backend "wgpu (default backend choice)" "$WGPU_DIR/release/overlay-anything"
measure_backend "wgpu forced GL (EGL)" "$WGPU_DIR/release/overlay-anything" WGPU_BACKEND=gl
