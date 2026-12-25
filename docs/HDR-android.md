# HDR on Android

Foyer's Android player (libmpv, `vo=gpu` + `gpu-context=android`) now handles HDR video like this:

1. **Display detection** (`PlayerActivity.detectDisplayHdr`): `Display.isHdr` and the supported HDR types (HDR10, HLG, Dolby Vision, HDR10+). If the screen is HDR-capable, the window is put in `COLOR_MODE_HDR` and mpv uses `vo=gpu-next`, which supports colorspace hints.
2. **Video detection** (on file load): mpv `video-params/gamma` = `pq` or `hlg` means HDR. Dolby Vision files play their HDR10 base layer.
3. **Decision** (`HdrLogic.kt`, unit tested in `HdrLogicTest`):
   - SDR video: untouched.
   - HDR video + capable display: passthrough (`target-colorspace-hint=yes`, `target-trc=pq|hlg`, `target-prim=bt.2020`).
   - Otherwise: tone-map to SDR (`tone-mapping=bt.2390`, `target-trc=srgb`, `target-prim=bt.709`, `hdr-compute-peak=auto`), so HDR files are never washed out.

## Limits
- Real HDR output cannot be verified in CI (the emulator has no HDR display). CI checks unit tests, the build, and that the app launches.
- Whether mpv's Android EGL context actually presents a 10-bit/PQ surface depends on the device GPU driver and libmpv build (`dev.jdtech.mpv:libmpv:1.1.0`). If the surface stays SDR, the signal falls back to the display's own handling, which may look dim or wrong. Test on hardware.
- Dolby Vision profile 5 (no HDR10 base layer) will have wrong colours; profile 7/8 play as HDR10.
- HDR10+ dynamic metadata is not used.
