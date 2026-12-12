#!/bin/sh
# Use scene velocity/depth. Keep full textures and the console render scale.
set -eu
cd "$(dirname "$0")/../.."
export MACBOX_FG_AUTO="${MACBOX_FG_AUTO:-1}"
export MACBOX_FG_AUTO_UI="${MACBOX_FG_AUTO_UI:-zero-motion}"
export MACBOX_METAL_INDIRECT_COMPUTE_CUT="${MACBOX_METAL_INDIRECT_COMPUTE_CUT:-1}"
export MACBOX_HEAP_DEFER_GUARD="${MACBOX_HEAP_DEFER_GUARD:-0}"
export MACBOX_GRAPHICS_BUDGET_MS="${MACBOX_GRAPHICS_BUDGET_MS:-12}"
export MACBOX_COMPUTE_BUDGET_MS="${MACBOX_COMPUTE_BUDGET_MS:-12}"
export MACBOX_ONE_PAD="${MACBOX_ONE_PAD:-1}"
export MACBOX_AUDIO_MUTE="${MACBOX_AUDIO_MUTE:-1}"
exec ./macbox.sh run --preset quality --retina --window 1280x720 --fg --no-fullscreen --fps-hud "$@"
