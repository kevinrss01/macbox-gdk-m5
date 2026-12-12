#!/bin/sh
# Run the profile against a stub so no title, Wine or hardware is required.
set -eu
cd "$(dirname "$0")/../../.."
fixture=$(mktemp -d "${TMPDIR:-/tmp}/macbox-profile.XXXXXX")
trap 'rm -f "$fixture/macbox.sh" "$fixture/tools/macos/series-x-m5-native.sh"; rmdir "$fixture/tools/macos" "$fixture/tools" "$fixture"' EXIT
mkdir -p "$fixture/tools/macos"
cp tools/macos/series-x-m5-native.sh "$fixture/tools/macos/"
cat > "$fixture/macbox.sh" <<'STUB'
#!/bin/sh
set -eu
test "$MACBOX_GAME_MODE:$MACBOX_FG_AUTO:$MACBOX_METALFX_FG" = 0:0:0
test "$MACBOX_METAL_INDIRECT_COMPUTE_CUT:$MACBOX_COLD_UNRESIDENT" = 1:0
test "$MACBOX_HEAP_DEFER_GUARD:$MACBOX_PIPELINE_SKIP" = 0:0
test -z "${MACBOX_GRAPHICS_BUDGET_MS+x}${MACBOX_COMPUTE_BUDGET_MS+x}"
test "$MACBOX_METAL_LAZY_CPU_WRAPS:$MACBOX_MLOCK_XMEM:$MACBOX_SPLIT_WRAPS_MB" = 1:0:32
test "$MACBOX_TIGHT_HEAPS:$MACBOX_TEXTURE_UNUSED_MB" = 1:96
test "$MACBOX_AUDIO_MUTE:$MACBOX_ONE_PAD" = "$EXPECTED"
test "$#" = 11
test "$1 $2 $3 $4 $5 $6" = 'run --preset quality --retina --window 1280x720'
test "$7 $8 $9 ${10}" = '--no-fg --rt-compress --no-fullscreen --fps-hud'
test "${11}" = 'synthetic app.exe'
STUB
chmod +x "$fixture/macbox.sh"
unset MACBOX_AUDIO_MUTE MACBOX_ONE_PAD
export MACBOX_GRAPHICS_BUDGET_MS=12 MACBOX_COMPUTE_BUDGET_MS=12 MACBOX_PIPELINE_SKIP=1
export MACBOX_GAME_MODE=1 MACBOX_FG_AUTO=1 MACBOX_METALFX_FG=1
EXPECTED=1:1 sh "$fixture/tools/macos/series-x-m5-native.sh" 'synthetic app.exe'
EXPECTED=0:0 MACBOX_AUDIO_MUTE=0 MACBOX_ONE_PAD=0 sh "$fixture/tools/macos/series-x-m5-native.sh" 'synthetic app.exe'
