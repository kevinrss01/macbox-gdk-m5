#!/bin/sh
# Opt-in Series S profile for actual rendered frames on M5.
set -eu
cd "$(dirname "$0")/../.."

# Pick the primary display by default so the pointer on a 1x monitor
# does not change the backing scale. An explicit empty value opts out.
export MACBOX_WINDOW_SECONDARY="${MACBOX_WINDOW_SECONDARY-64,64}"
export MACBOX_GAME_MODE="${MACBOX_GAME_MODE:-1}"
export MACBOX_METALFX_FG=0 MACBOX_FG_AUTO=0
export MACBOX_METAL_INDIRECT_COMPUTE_CUT=1 MACBOX_COLD_UNRESIDENT=0
export MACBOX_HEAP_DEFER_GUARD=0 MACBOX_PIPELINE_SKIP=0
unset MACBOX_GRAPHICS_BUDGET_MS MACBOX_COMPUTE_BUDGET_MS
export MACBOX_PIPELINE_WORKERS="${MACBOX_PIPELINE_WORKERS:-8}"
export MACBOX_METAL_COMPILER_JOBS="${MACBOX_METAL_COMPILER_JOBS:-6}"
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-6}"
export MACBOX_METAL_LAZY_CPU_WRAPS=1 MACBOX_MLOCK_XMEM=0 MACBOX_SPLIT_WRAPS_MB=32
export MACBOX_TIGHT_HEAPS="${MACBOX_TIGHT_HEAPS:-0}" MACBOX_TEXTURE_UNUSED_MB=96

# Preserve both synchronization paths when using the Metal 4 encoder.
export MACBOX_METAL4_CMD="${MACBOX_METAL4_CMD:-1}"
export MACBOX_MTL4_SYNC_MODE="${MACBOX_MTL4_SYNC_MODE:-both}"
export MACBOX_METAL_CHUNK_WORDS="${MACBOX_METAL_CHUNK_WORDS:-36000}"
export MACBOX_METAL_RECORD_FIRST="${MACBOX_METAL_RECORD_FIRST:-1}"
export MACBOX_METAL_LATE_SUBMIT="${MACBOX_METAL_LATE_SUBMIT:-1}"
export MACBOX_METAL_STAGE_VIEWED="${MACBOX_METAL_STAGE_VIEWED:-1}"
export MACBOX_UPLOAD_ASSIST="${MACBOX_UPLOAD_ASSIST:-1}"

exec ./macbox.sh run --preset high --retina --window 1280x720 \
    --render-scale 1.0 --max-tex-dim 0 --no-fg --no-rt-compress \
    --no-fullscreen --no-fps-hud "$@"
