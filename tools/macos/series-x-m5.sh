#!/bin/sh
# Experimental Series X presentation profile for an M5 Max with 64 GiB.
# Keep the console render path and all texture mips. Only fit the final
# image to the drawable before flow estimation. --no-fg disables interpolation.
set -eu
cd "$(dirname "$0")/../.."
export MACBOX_METALFX_FG_FLOW="${MACBOX_METALFX_FG_FLOW:-1}"
export MACBOX_METALFX_FG_FLOW_GUARD="${MACBOX_METALFX_FG_FLOW_GUARD:-1}"
export MACBOX_METALFX_FG_DOWNSCALE="${MACBOX_METALFX_FG_DOWNSCALE:-1}"
export MACBOX_HEAP_DEFER_GUARD="${MACBOX_HEAP_DEFER_GUARD:-0}"
export MACBOX_METAL_INDIRECT_COMPUTE_CUT="${MACBOX_METAL_INDIRECT_COMPUTE_CUT:-1}"
export MACBOX_GRAPHICS_BUDGET_MS="${MACBOX_GRAPHICS_BUDGET_MS:-12}"
export MACBOX_COMPUTE_BUDGET_MS="${MACBOX_COMPUTE_BUDGET_MS:-12}"
exec ./macbox.sh run --preset quality --retina --window 1280x720 --fg --no-fullscreen --fps-hud "$@"
