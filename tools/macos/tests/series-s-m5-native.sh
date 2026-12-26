#!/bin/sh
# Exercise just the environment and CLI parser. No client or GPU needed.
set -eu
cd "$(dirname "$0")/../../.."
fixture=$(mktemp -d "${TMPDIR:-/tmp}/macbox-series-s.XXXXXX")
trap 'rm -f "$fixture/macbox.sh" "$fixture/tools/macos/series-s-m5-native.sh"; rmdir "$fixture/tools/macos" "$fixture/tools" "$fixture"' EXIT
mkdir -p "$fixture/tools/macos"
cp tools/macos/series-s-m5-native.sh "$fixture/tools/macos/"
cat > "$fixture/macbox.sh" <<'STUB'
#!/bin/sh
set -eu
test "$MACBOX_WINDOW_SECONDARY:$MACBOX_GAME_MODE:$MACBOX_TIGHT_HEAPS" = "$DISPLAY_MODE"
test "$MACBOX_PIPELINE_WORKERS:$MACBOX_METAL_COMPILER_JOBS:$RAYON_NUM_THREADS" = "$JOBS"
test "$MACBOX_METAL4_CMD:$MACBOX_MTL4_SYNC_MODE:$MACBOX_METAL_CHUNK_WORDS" = "$ENCODER"
test "$MACBOX_METAL_RECORD_FIRST:$MACBOX_METAL_LATE_SUBMIT:$MACBOX_METAL_STAGE_VIEWED:$MACBOX_UPLOAD_ASSIST" = "$WORK"
test "$MACBOX_FG_AUTO:$MACBOX_METALFX_FG:$MACBOX_PIPELINE_SKIP" = 0:0:0
test "$MACBOX_METAL_INDIRECT_COMPUTE_CUT:$MACBOX_COLD_UNRESIDENT:$MACBOX_HEAP_DEFER_GUARD" = 1:0:0
test "$MACBOX_METAL_LAZY_CPU_WRAPS:$MACBOX_MLOCK_XMEM:$MACBOX_SPLIT_WRAPS_MB:$MACBOX_TEXTURE_UNUSED_MB" = 1:0:32:96
test -z "${MACBOX_GRAPHICS_BUDGET_MS+x}${MACBOX_COMPUTE_BUDGET_MS+x}"
test "${MACBOX_AUDIO_MUTE-unset}:${MACBOX_ONE_PAD-unset}" = "$INPUTS"
test "$1 $2 $3" = 'run --preset high'
test "$#" = 17
test "${15}" = 'synthetic app.exe'
test "${16}" = '--'
test "${17}" = 'sample argument'
STUB
chmod +x "$fixture/macbox.sh"
profile="$fixture/tools/macos/series-s-m5-native.sh"
export MACBOX_GRAPHICS_BUDGET_MS=12 MACBOX_COMPUTE_BUDGET_MS=12 MACBOX_PIPELINE_SKIP=1
export MACBOX_FG_AUTO=1 MACBOX_METALFX_FG=1
unset MACBOX_WINDOW_SECONDARY MACBOX_GAME_MODE MACBOX_TIGHT_HEAPS
unset MACBOX_PIPELINE_WORKERS MACBOX_METAL_COMPILER_JOBS RAYON_NUM_THREADS
unset MACBOX_METAL4_CMD MACBOX_MTL4_SYNC_MODE MACBOX_METAL_CHUNK_WORDS
unset MACBOX_METAL_RECORD_FIRST MACBOX_METAL_LATE_SUBMIT MACBOX_METAL_STAGE_VIEWED MACBOX_UPLOAD_ASSIST
unset MACBOX_AUDIO_MUTE MACBOX_ONE_PAD MACBOX_PAIRED_MAX_VGPRS MACBOX_PAIRED_WAVES
export DISPLAY_MODE=64,64:1:0 JOBS=8:6:6 ENCODER=1:both:36000 WORK=1:1:1:1 INPUTS=unset:unset
sh "$profile" 'synthetic app.exe' -- 'sample argument'
MACBOX_WINDOW_SECONDARY= MACBOX_GAME_MODE=0 MACBOX_TIGHT_HEAPS=1 DISPLAY_MODE=:0:1 \
    MACBOX_PIPELINE_WORKERS=4 MACBOX_METAL_COMPILER_JOBS=2 RAYON_NUM_THREADS=3 JOBS=4:2:3 \
    MACBOX_METAL4_CMD=0 MACBOX_METAL_CHUNK_WORDS=20000 ENCODER=0:both:20000 \
    MACBOX_METAL_RECORD_FIRST=0 MACBOX_METAL_LATE_SUBMIT=0 MACBOX_METAL_STAGE_VIEWED=0 MACBOX_UPLOAD_ASSIST=0 WORK=0:0:0:0 \
    MACBOX_AUDIO_MUTE=0 MACBOX_ONE_PAD=0 INPUTS=0:0 sh "$profile" 'synthetic app.exe' -- 'sample argument'

# A lower quality preset exported by an earlier shell must not leak in.
export MACBOX_RENDER_SCALE=0.75 MACBOX_METAL_MAX_TEX_DIM=128
resolved=$(sh tools/macos/series-s-m5-native.sh --dry-run 'synthetic app.exe')
for setting in MACBOX_RENDER_SCALE=1.0 MACBOX_METAL_MAX_TEX_DIM=0 MACBOX_WINDOW_MAX=1280x720 \
    MACBOX_METAL_RETINA=1 MACBOX_METALFX_FG=0 MACBOX_METAL_RT_COMPRESS=0 MACBOX_FULLSCREEN=0 \
    MACBOX_PAIRED_MAX_VGPRS=36 MACBOX_FPS_HUD=0
do
    printf '%s\n' "$resolved" | grep -Fxq "  $setting"
done
printf '%s\n' "$resolved" | grep -Fq -- '--console series-s synthetic app.exe'
sh tools/macos/series-s-m5-native.sh --fps-hud --dry-run 'synthetic app.exe' | grep -Fxq '  MACBOX_FPS_HUD=1'
