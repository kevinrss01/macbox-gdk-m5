# Measuring rendered frames on M5

Use this opt-in profile from the repository root with a local executable outside the checkout.
The default console is Series X. For the Series S comparison, pass the high preset.

```sh
tools/macos/series-x-m5-native.sh "/path/to/app.exe"
tools/macos/series-x-m5-native.sh --preset high "/path/to/app.exe"
```

By default both commands disable frame generation, keep full texture dimensions, use a Retina window
and request lossless render-target compression. The application still controls its internal
resolution and may use temporal upscaling. The M key toggles this process's audio, initially
muted. The standard launcher requests Game Mode for the session when the system
policy is automatic and the developer tool is available. Set MACBOX_GAME_MODE=0
to opt out. This does not change the Mac's energy mode.

For an optional interpolation comparison, pass `--fg`. The profile uses a
pre-UI image with the real interface composited over each intermediate frame.
It skips interpolation on missing pre-UI copies. This can lower the displayed
rate. Real-frame counts exclude generated images. The default avoids interpolation
entirely. Test small text, map markers, glass and character edges during a pan.

The profile defers CPU-only mappings until GPU use, limits the cache of unused textures
to 96 MiB and retains ordering for indirect compute. It clears pipeline wait overrides so
a late shader can delay a frame instead of dropping a pass. First launches can still stutter.

For a comparison, use the same scene and input sequence after warming each cache.
Measure real frame intervals, including stalls. A menu at the frame cap says little about
a camera pan. Use `--dry-run` before the executable to check the resolved options without
starting a session. The shell regression test runs without game files.

```sh
sh tools/macos/tests/series-x-m5-native.sh
```
