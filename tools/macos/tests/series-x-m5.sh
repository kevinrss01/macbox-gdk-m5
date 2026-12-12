#!/bin/sh
# Synthetic arguments only. Never boot a title or a Wine prefix.
set -eu
cd "$(dirname "$0")/../../.."
fixture=$(mktemp -d)
trap 'rm -f "$fixture/macbox.sh" "$fixture/tools/macos/series-x-m5.sh"; rmdir "$fixture/tools/macos" "$fixture/tools" "$fixture"' EXIT
mkdir -p "$fixture/tools/macos"
cp tools/macos/series-x-m5.sh "$fixture/tools/macos/"
cat > "$fixture/macbox.sh" <<'STUB'
#!/bin/sh
set -eu
test "$MACBOX_METALFX_FG_FLOW" = 1
test "$MACBOX_METALFX_FG_FLOW_GUARD" = 1
test "$MACBOX_METAL_INDIRECT_COMPUTE_CUT" = 1
test "$MACBOX_METALFX_FG_DOWNSCALE" = 1
test "$MACBOX_HEAP_DEFER_GUARD" = 0
test "$MACBOX_GRAPHICS_BUDGET_MS" = 12
test "$MACBOX_COMPUTE_BUDGET_MS" = 12
test "$*" = "run --preset quality --retina --window 1280x720 --fg --no-fullscreen --fps-hud --no-fg --mute synthetic app.exe"
test "${10}" = '--no-fg'
test "${12}" = 'synthetic app.exe'
STUB
chmod +x "$fixture/macbox.sh"
unset MACBOX_METALFX_FG_FLOW MACBOX_METALFX_FG_DOWNSCALE MACBOX_GRAPHICS_BUDGET_MS MACBOX_COMPUTE_BUDGET_MS
unset MACBOX_HEAP_DEFER_GUARD MACBOX_METALFX_FG_FLOW_GUARD MACBOX_METAL_INDIRECT_COMPUTE_CUT
sh "$fixture/tools/macos/series-x-m5.sh" --no-fg --mute 'synthetic app.exe'
