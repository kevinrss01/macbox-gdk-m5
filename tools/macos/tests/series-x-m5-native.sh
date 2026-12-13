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
test "$MACBOX_GAME_MODE:$MACBOX_FG_AUTO:$MACBOX_METALFX_FG" = "$EXPECT_MODE"
if [ "$MACBOX_FG_AUTO" = 1 ]; then
    test "$MACBOX_FG_AUTO_UI:$MACBOX_FG_AUTO_UI_STRICT:$MACBOX_FG_AUTO_UI_PRE" = mask:1:auto
    test "$MACBOX_FG_AUTO_UI_DILATE:$MACBOX_FG_AUTO_UI_HOLD" = 4:1
fi
test "$MACBOX_METAL_INDIRECT_COMPUTE_CUT:$MACBOX_COLD_UNRESIDENT" = 1:0
test "$MACBOX_HEAP_DEFER_GUARD:$MACBOX_PIPELINE_SKIP" = 0:0
test -z "${MACBOX_GRAPHICS_BUDGET_MS+x}${MACBOX_COMPUTE_BUDGET_MS+x}"
test "$MACBOX_METAL_LAZY_CPU_WRAPS:$MACBOX_MLOCK_XMEM:$MACBOX_SPLIT_WRAPS_MB" = 1:0:32
test "$MACBOX_TIGHT_HEAPS:$MACBOX_TEXTURE_UNUSED_MB" = 1:96
test "${MACBOX_AUDIO_MUTE-unset}:${MACBOX_ONE_PAD-unset}" = "${INPUTS:-unset:unset}"
test "${MACBOX_AUDIO_FOLLOW_DEFAULT-unset}:${MACBOX_AUDIO_DEFAULT_ONLY-unset}" = "${INPUTS:-unset:unset}"
test "$MACBOX_PIPELINE_WORKERS:$MACBOX_METAL_COMPILER_JOBS" = "$JOBS"
test "$#" = "$NARGS"
test "$1 $2 $3 $4 $5 $6" = 'run --preset quality --retina --window 1280x720'
test "$7 $8 $9 ${10}" = '--no-fg --no-rt-compress --no-fullscreen --fps-hud'
for last do :; done
test "$last" = 'synthetic app.exe'
STUB
chmod +x "$fixture/macbox.sh"
unset INPUTS MACBOX_AUDIO_MUTE MACBOX_ONE_PAD MACBOX_AUDIO_FOLLOW_DEFAULT MACBOX_AUDIO_DEFAULT_ONLY
export MACBOX_GRAPHICS_BUDGET_MS=12 MACBOX_COMPUTE_BUDGET_MS=12 MACBOX_PIPELINE_SKIP=1
unset MACBOX_GAME_MODE MACBOX_PIPELINE_WORKERS MACBOX_METAL_COMPILER_JOBS
export MACBOX_FG_AUTO=1 MACBOX_METALFX_FG=1 MACBOX_FG_AUTO_UI=zero-motion
export EXPECT_MODE=1:0:0 NARGS=11 JOBS=8:6
sh "$fixture/tools/macos/series-x-m5-native.sh" 'synthetic app.exe'
JOBS=4:2 MACBOX_PIPELINE_WORKERS=4 MACBOX_METAL_COMPILER_JOBS=2 \
    EXPECT_MODE=0:0:0 MACBOX_GAME_MODE=0 INPUTS=0:0 MACBOX_AUDIO_MUTE=0 MACBOX_ONE_PAD=0 \
    MACBOX_AUDIO_DEFAULT_ONLY=0 MACBOX_AUDIO_FOLLOW_DEFAULT=0 sh "$fixture/tools/macos/series-x-m5-native.sh" 'synthetic app.exe'

EXPECT_MODE=1:1:0 NARGS=12 sh "$fixture/tools/macos/series-x-m5-native.sh" --fg 'synthetic app.exe'
NARGS=13 sh "$fixture/tools/macos/series-x-m5-native.sh" --fg --no-fg 'synthetic app.exe'

# Check the actual two-pass preset parser too. The Series S override
# must select its own console and wave configuration, with FG still off.
unset MACBOX_METAL_MAX_TEX_DIM MACBOX_RENDER_SCALE MACBOX_PAIRED_MAX_VGPRS
unset MACBOX_METAL_HW_RT MACBOX_PAIRED_WAVES
check_preset() {
    expected=$1
    vgprs=$2
    shift 2
    resolved=$(sh tools/macos/series-x-m5-native.sh "$@" --dry-run 'synthetic app.exe')
    for setting in "MACBOX_PAIRED_MAX_VGPRS=$vgprs" MACBOX_METALFX_FG=0 MACBOX_METAL_RETINA=1 \
        MACBOX_METAL_MAX_TEX_DIM=0 MACBOX_METAL_RT_COMPRESS=0 MACBOX_METAL_HW_RT=0
    do
        printf '%s\n' "$resolved" | grep -Fxq "  $setting"
    done
    printf '%s\n' "$resolved" | grep -Fq -- "--console $expected synthetic app.exe"
}
check_preset series-x 64
check_preset series-s 36 --preset high

sh tools/macos/series-x-m5-native.sh --fg --dry-run 'synthetic app.exe' | grep -Fxq '  MACBOX_METALFX_FG=1'

sh tools/macos/series-x-m5-native.sh --rt-compress --dry-run 'synthetic app.exe' | grep -Fxq '  MACBOX_METAL_RT_COMPRESS=1'
