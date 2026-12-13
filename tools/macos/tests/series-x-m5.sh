#!/bin/sh
# Exercise the launcher in isolation, with no executable or user data.
set -eu
cd "$(dirname "$0")/../../.."
fixture=$(mktemp -d)
trap 'rm -f "$fixture/macbox.sh" "$fixture/tools/macos/series-x-m5.sh"; rmdir "$fixture/tools/macos" "$fixture/tools" "$fixture"' EXIT
mkdir -p "$fixture/tools/macos"
cp tools/macos/series-x-m5.sh "$fixture/tools/macos/"
cat > "$fixture/macbox.sh" <<'STUB'
#!/bin/sh
set -eu
test "$MACBOX_FG_AUTO" = 1
test "$MACBOX_HEAP_DEFER_GUARD" = 0
test "$MACBOX_METAL_INDIRECT_COMPUTE_CUT" = 1
test "$MACBOX_GRAPHICS_BUDGET_MS" = 12
test "$MACBOX_COMPUTE_BUDGET_MS" = 12
test -z "${MACBOX_ONE_PAD+x}"
test "$1" = run
test "$3" = quality
test "$6" = 1280x720
test "$7" = --fg
test "$9" = --fps-hud
if [ "$#" -eq 10 ]; then
    test -z "${MACBOX_AUDIO_MUTE+x}"
    test "$MACBOX_FG_AUTO_UI" = zero-motion
    test "${10}" = 'synthetic app.exe'
else
    test "$#" -eq 11
    test "$MACBOX_AUDIO_MUTE" = 0
    test "$MACBOX_FG_AUTO_UI" = mask
    test "${10}" = --no-fg
    test "${11}" = 'synthetic app.exe'
fi
STUB
chmod +x "$fixture/macbox.sh"
unset MACBOX_FG_AUTO MACBOX_FG_AUTO_UI MACBOX_METAL_INDIRECT_COMPUTE_CUT MACBOX_HEAP_DEFER_GUARD
unset MACBOX_GRAPHICS_BUDGET_MS MACBOX_COMPUTE_BUDGET_MS MACBOX_ONE_PAD MACBOX_AUDIO_MUTE
sh "$fixture/tools/macos/series-x-m5.sh" 'synthetic app.exe'
MACBOX_FG_AUTO_UI=mask MACBOX_AUDIO_MUTE=0 sh "$fixture/tools/macos/series-x-m5.sh" --no-fg 'synthetic app.exe'
