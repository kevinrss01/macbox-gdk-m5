#!/bin/sh
# Experimental Series X profile for real-frame measurements on M5.
# Keep the console render scale. The title may still use temporal upscaling.
set -eu
cd "$(dirname "$0")/../.."
# run.sh scopes Game Mode to the session and respects a manual policy.
export MACBOX_GAME_MODE="${MACBOX_GAME_MODE:-1}"
# No interpolation by default. Explicit --fg enables scene vectors with a
# real-UI composite. Never interpolate a final color with the UI baked in.
export MACBOX_FG_AUTO=0 MACBOX_METALFX_FG=0
for arg do
    case "$arg" in
        --fg) MACBOX_FG_AUTO=1 ;;
        --no-fg) MACBOX_FG_AUTO=0 ;;
        --) break ;;
    esac
done
if [ "$MACBOX_FG_AUTO" = 1 ]; then
    export MACBOX_FG_AUTO_UI=mask MACBOX_FG_AUTO_UI_STRICT=1
    export MACBOX_FG_AUTO_UI_PRE=auto MACBOX_FG_AUTO_UI_DILATE=4 MACBOX_FG_AUTO_UI_HOLD=1
fi
export MACBOX_METAL_INDIRECT_COMPUTE_CUT=1 MACBOX_COLD_UNRESIDENT=0
export MACBOX_HEAP_DEFER_GUARD=0 MACBOX_PIPELINE_SKIP=0
# Leave CPU time for the title and audio during cold pipeline compilation.
export MACBOX_PIPELINE_WORKERS="${MACBOX_PIPELINE_WORKERS:-8}"
export MACBOX_METAL_COMPILER_JOBS="${MACBOX_METAL_COMPILER_JOBS:-6}"
# A positive budget opts into dropping uncompiled passes even with SKIP=0.
unset MACBOX_GRAPHICS_BUDGET_MS MACBOX_COMPUTE_BUDGET_MS
# Defer CPU-only mappings until GPU use. Limit unused textures, never
# the resolution of textures that are actually in use.
export MACBOX_METAL_LAZY_CPU_WRAPS=1 MACBOX_MLOCK_XMEM=0 MACBOX_SPLIT_WRAPS_MB=32
export MACBOX_TIGHT_HEAPS=1 MACBOX_TEXTURE_UNUSED_MB=96
export MACBOX_AUDIO_MUTE="${MACBOX_AUDIO_MUTE:-1}"
# Some clients retain a stale endpoint across Bluetooth changes.
export MACBOX_AUDIO_FOLLOW_DEFAULT="${MACBOX_AUDIO_FOLLOW_DEFAULT:-1}"
export MACBOX_AUDIO_DEFAULT_ONLY="${MACBOX_AUDIO_DEFAULT_ONLY:-1}"
export MACBOX_ONE_PAD="${MACBOX_ONE_PAD:-1}"
exec ./macbox.sh run --preset quality --retina --window 1280x720 --no-fg --no-rt-compress --no-fullscreen --fps-hud "$@"
