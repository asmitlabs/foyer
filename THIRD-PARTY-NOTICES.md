# Third-party notices

## mpv / libmpv

The Windows build of Foyer includes **libmpv** (the library form of the [mpv](https://mpv.io) media player), which plays the videos inside the Foyer window. On first use Foyer unpacks it to `%LOCALAPPDATA%\Foyer\bin` and loads it at run time.

- Project and source code: <https://github.com/mpv-player/mpv>
- mpv is licensed under the GNU GPL version 2 or later (and LGPL version 2.1 or later for the libmpv client library when built without GPL-only features). The prebuilt library used here is a GPL build, which is why Foyer is distributed under a GPL-compatible licence. See <https://github.com/mpv-player/mpv/blob/master/Copyright> and <https://github.com/mpv-player/mpv/blob/master/LICENSE.GPL>.
- The binary is bundled unmodified from the release below. It statically includes FFmpeg, libass, libplacebo and other libraries under their own licences (LGPL/GPL and others); their sources and licences are listed in the build project.

Exact build used:

| | |
|---|---|
| Build project | [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake) (build scripts and the source of every component are in this repository) |
| Release | [`20261210`](https://github.com/shinchiro/mpv-winbuild-cmake/releases/tag/20261210) |
| Archive | `mpv-dev-x86_64-20261210-git-afd386480c.7z` |
| Archive SHA-256 | `9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5` |
| `libmpv-2.dll` SHA-256 | `0cdea144d82472c0fa7b74e6184d30cbea123d2bcad9f4f8dec9bded4fccb62a` |
| mpv version | v0.42.0-269-gafd386480 (source commit `afd386480c`) |
| FFmpeg | N-129782-ga08586ab6 |

The values are pinned and verified in `tools/fetch-libmpv.ps1` before every build. Anyone can obtain the same file from the release link above and compare the hash.

To use a different libmpv, build Foyer without `vendor/libmpv-2.dll.gz` and place your own `libmpv-2.dll` next to `foyer.exe` (or set `FOYER_LIBMPV` to its path).
