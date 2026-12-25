# HDR on Windows

Foyer's SDR player draws video with libmpv's *render API* into Foyer's own OpenGL (glow) window. That surface is
8-bit SDR, so HDR videos can only be tone-mapped to SDR there. Real HDR needs a swap chain that Windows treats as HDR
(scRGB or 10-bit PQ), which mpv only creates with its own Direct3D 11 output.

## How it works

* `src/hdr.rs` holds the HDR player and all decisions. mpv runs with `vo=gpu-next`, `gpu-context=d3d11`,
  `target-colorspace-hint=yes` and `hwdec=d3d11va`, and `wid` set to Foyer's window. mpv then makes one child window
  inside Foyer's window and draws into it, so playback stays in Foyer's window. Foyer keeps that child window sized
  to its own client area, hands it the keyboard, and turns its own window full screen when asked (mpv cannot make a
  window it does not own full screen).
* egui cannot paint over a native child window, so the controls are `assets/player.lua`, an mpv script styled like
  Foyer's player: top bar with Back, title and HDR badge; bottom bar with the amber seek bar, Play / Pause, previous /
  next episode, -5s / +5s, mute and volume, audio and subtitle track, subtitle size and full screen, and the Info panel (I). It uses Space
  Grotesk. Foyer writes the script and the font to `%APPDATA%\foyer\player\` and passes what only it knows (track
  labels, full screen state, the Info rows and the HDR badge) through `user-data/foyer/*` properties; the script asks Foyer for full screen with
  `script-message foyer-fullscreen`.
* Keys match the SDR player: Space, arrows (seek and volume), M, F or double-click, Esc, P / N and Page Up / Page Down,
  `[` and `]`, Q closes.
* Setting **HDR** at the bottom of the library window:
  * **Auto** (default): the SDR player opens the video as before. Once mpv knows the video's color space
    (`video-params/gamma` is `pq` or `hlg`, primaries not BT.709) **and** Windows reports HDR switched on
    (`DisplayConfigGetDeviceInfo`, advanced color info), Foyer reopens the same video at the same position in the HDR
    player, in the same window. Everything else stays in the SDR player unchanged.
  * **Always**: every video opens in the HDR player (on an SDR display mpv tone-maps).
  * **Off**: never.
* The whole folder is queued in mpv's playlist, so next / previous episode work, and at the end of an episode a
  five-second "Next episode in" countdown (Play now / Cancel) starts the next one, as in the SDR player (`keep-open=always`
  keeps the last frame up meanwhile). Resume positions
  and watched marks are saved for each episode, as in the SDR player. Volume and subtitle size are saved when it
  closes.
* If the HDR player cannot start (options rejected, or no video output within 20 s of opening a video), Foyer falls
  back to the SDR player at the same position.

## Options considered

1. **mpv child window, controls drawn by egui in a second always-on-top window.** The overlay window must follow move,
   resize, full screen and focus. Fragile.
2. **ANGLE / D3D11 swap chain with scRGB under egui.** Needs replacing eframe's glow backend and shipping ANGLE, plus
   writing the whole color pipeline ourselves. Far too large and risky. (eframe's "embedded view below the surface"
   only works with wgpu on DX12 on Windows.)
3. **mpv's own top-level window.** Used until this version. HDR works, but playback opens a second window with mpv's
   look.
4. **mpv child window inside Foyer's window, controls drawn by mpv with a Foyer-styled script (chosen).** One window,
   Foyer's look, and HDR output is exactly what mpv does on its own.

## Limitations

* "HDR enabled" is true if any active display has HDR on; Foyer does not check which display the window is on.
* Dolby Vision is played as its HDR10 base layer (or SDR if the file has none).
* Verified only by CI (build, unit tests, libmpv accepts every option); actual HDR output needs an HDR display.
