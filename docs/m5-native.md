# Measuring rendered frames on M5

Use the opt-in profiles from the repository root with a local executable outside the checkout.
Inspect the resolved Series S settings without starting a session.

```sh
tools/macos/series-s-m5-native.sh --dry-run "/path/to/app.exe"
sh tools/macos/tests/series-s-m5-native.sh
```

The Series S profile selects High, full render scale, uncapped texture dimensions
and a 1280 × 720 point Retina window. The application controls the actual
render resolution. A 2× backing surface does not imply 1440p rendering.
The profile defaults to real frames, hides the HUD and leaves audio and input
preferences alone. Use `--fps-hud` for an overlay. Set `MACBOX_WINDOW_SECONDARY`
to an empty value to let the window follow the pointer.

The profile opts into Metal 4 encoding with both synchronization paths,
late submission, upload assistance and reusable heaps. It clears pipeline
wait budgets to avoid skipping render passes. The profile is experimental.
A separate texture transfer and upscaling experiment triggered a GPU recovery.
That experimental path is excluded. End-to-end GPU validation of this
revision is still pending. No sustained frame rate is guaranteed.

The existing Series X profile can also select Series S with the high preset
for a comparison without the submission and upload settings above.

```sh
tools/macos/series-x-m5-native.sh "/path/to/app.exe"
tools/macos/series-x-m5-native.sh --preset high "/path/to/app.exe"
```

By default both commands disable frame generation, keep full texture dimensions, use a Retina window
and leave render-target compression off, matching the upstream presets. To compare it,
pass `--rt-compress`. The application still controls its internal
resolution and may use temporal upscaling.

The standard launcher requests Game Mode for
the session when the system
policy is automatic and the developer tool is available. Set MACBOX_GAME_MODE=0
to opt out. This does not change the Mac's energy mode.

For an optional interpolation comparison, pass `--fg`. The profile uses a
pre-UI image with the real interface composited over each intermediate frame.
It skips interpolation on missing pre-UI copies. This can lower the displayed
rate. Real-frame counts exclude generated images. The default avoids interpolation
entirely. Test small text, map markers, glass and character edges during a pan.

The profile defers CPU-only mappings until GPU use, limits the cache of unused textures
to 96 MiB and retains ordering for indirect compute. It clears pipeline wait overrides so
a late shader can delay a frame instead of dropping a pass. Cold starts can still
stall if a frame hits the runtime's hard wait limit.

The profile defaults to eight pipeline workers and six concurrent Metal
compiler jobs. Override these with `MACBOX_PIPELINE_WORKERS` and
`MACBOX_METAL_COMPILER_JOBS`. When the HUD shows a large initial
`Compiling` queue, let it drain before leaving the menu. Keep the shader
and Metal caches between runs. This profile leaves all controls available.

For a comparison, use the same scene and input sequence after warming each cache.
Measure real frame intervals, including stalls. A menu at the frame cap says little about
a camera pan. Use `--dry-run` before the executable to check the resolved options without
starting a session. The shell regression test runs without game files.

```sh
sh tools/macos/tests/series-x-m5-native.sh
```
