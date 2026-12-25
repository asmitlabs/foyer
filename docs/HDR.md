# HDR on Windows

Foyer's built-in player draws video with libmpv's *render API* into Foyer's own OpenGL (glow) window. That window is an
8-bit SDR surface, so HDR videos can only be tone-mapped to SDR there. Real HDR needs a swap chain that Windows
treats as HDR (scRGB or 10-bit PQ), which mpv only creates with its own Direct3D 11 output.

## Options considered

1. **mpv child window (`wid`) inside Foyer, controls drawn by egui.** egui cannot paint over a native child window
   (the "airspace" problem), and a child HWND of an OpenGL window cannot switch the display to HDR cleanly. Controls
   would need a second always-on-top overlay window that must follow move, resize, full screen and focus. Fragile and
   impossible to verify without a screen.
2. **ANGLE / D3D11 swap chain with scRGB under egui.** Needs replacing eframe's glow backend and shipping ANGLE, plus
   writing the whole color pipeline ourselves. Far too large and risky.
3. **mpv's own top-level window (chosen).** `vo=gpu-next`, `gpu-context=d3d11`, `target-colorspace-hint=yes`,
   `hwdec=d3d11va`. mpv owns the window, so HDR passthrough, tone-mapping, full screen and its on-screen controller (OSC)
   all work the way they do in mpv itself. No airspace problem, no overlay.

## How it works

* `src/hdr.rs` holds the HDR player and all decisions. Setting **HDR** at the bottom of the library window:
  * **Auto** (default): the SDR player opens the video as before. Once mpv knows the video's color space
    (`video-params/gamma` is `pq` or `hlg`, primaries not BT.709) **and** Windows reports HDR switched on
    (`DisplayConfigGetDeviceInfo`, advanced color info), Foyer reopens the same video at the same position in the
    HDR window. Everything else stays in the SDR player unchanged.
  * **Always**: every video opens in the HDR window (on an SDR display mpv tone-maps).
  * **Off**: never.
* The whole folder is queued in mpv's playlist, so mpv's OSC previous / next buttons, `<` `>` and Page Up / Page Down
  move between episodes, and the next episode starts when one ends.
* Subtitle size (`[` `]`), volume and full screen (F / double-click) work in mpv's window. Volume and subtitle size are
  saved when it closes. Resume position is carried over when handing a video from the SDR player to the HDR window.
* If the HDR window cannot start (options rejected, or no video output within 20 s of opening a video), Foyer falls back
  to the built-in SDR player at the same position.

## Limitations

* HDR mode uses mpv's look (OSC), not Foyer's controls.
* "HDR enabled" is true if any active display has HDR on; Foyer does not check which display the window opens on.
* Dolby Vision is played as its HDR10 base layer (or SDR if the file has none).
* Verified only by CI (build, unit tests, libmpv accepts every option); actual HDR output needs an HDR display.
