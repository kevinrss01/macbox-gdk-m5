#!/bin/sh
# Experimental Series X profile for real-frame measurements on M5.
# Keep the console render scale. The title may still use temporal upscaling.
set -eu
cd "$(dirname "$0")/../.."
export MACBOX_GAME_MODE=0 MACBOX_FG_AUTO=0 MACBOX_METALFX_FG=0
export MACBOX_METAL_INDIRECT_COMPUTE_CUT=1 MACBOX_COLD_UNRESIDENT=0
export MACBOX_HEAP_DEFER_GUARD=0 MACBOX_PIPELINE_SKIP=0
# A positive budget opts into dropping uncompiled passes even with SKIP=0.
unset MACBOX_GRAPHICS_BUDGET_MS MACBOX_COMPUTE_BUDGET_MS
# Defer CPU-only mappings until GPU use. Limit unused textures, never
# the resolution of textures that are actually in use.
export MACBOX_METAL_LAZY_CPU_WRAPS=1 MACBOX_MLOCK_XMEM=0 MACBOX_SPLIT_WRAPS_MB=32
export MACBOX_TIGHT_HEAPS=1 MACBOX_TEXTURE_UNUSED_MB=96
export MACBOX_AUDIO_MUTE="${MACBOX_AUDIO_MUTE:-1}"
export MACBOX_ONE_PAD="${MACBOX_ONE_PAD:-1}"
exec ./macbox.sh run --preset quality --retina --window 1280x720 --no-fg --rt-compress --no-fullscreen --fps-hud "$@"
