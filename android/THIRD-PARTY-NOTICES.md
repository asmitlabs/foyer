# Third-party notices (Android app)

The Foyer Android app bundles **libmpv for Android** (`dev.jdtech.mpv:libmpv:1.1.0`,
<https://github.com/jarnedemeulemeester/libmpv-android>) so videos play inside the app.
Its own source code is MIT-licensed; the compiled libraries it contains link GPL components, so the
effective licence of the binaries, and therefore of the Foyer Android app that ships them, is
**GPL-3.0-or-later**.

| Component | Version | Licence |
| --------- | ------- | ------- |
| mpv | 0.42.0 | GPL-2.0-or-later |
| FFmpeg | 9.0.2 | GPL-3.0-or-later |
| libplacebo | 7.387.0 | LGPL-2.1-or-later |
| libass | 0.17.5 | ISC |
| lua | 5.2.4 | MIT |
| curl | 8.23.0 | curl licence (MIT-like) |
| mbedtls | 3.6.7 | Apache-2.0 |
| freetype | 2.15.0 | FreeType License or GPL-2.0-or-later |
| fontconfig | 2.18.3 | permissive |
| fribidi | 1.0.18 | LGPL-2.1-or-later |
| harfbuzz | 15.1.0 | Old MIT |
| libunibreak | 8.0 | Zlib |
| dav1d | 1.5.4 | BSD-2-Clause |
| libxml2 | 2.15.4 | MIT |

Versions are as listed by the libmpv-android project for release 1.1.0. Source for mpv, FFmpeg and the
other libraries is available from that project's build scripts
(<https://github.com/jarnedemeulemeester/libmpv-android/tree/main/buildscripts>) and from each upstream project.

Other dependencies: AppAuth (Apache-2.0), OkHttp (Apache-2.0), NanoHTTPD (BSD-3-Clause),
Coil (Apache-2.0), Jetpack Compose (Apache-2.0), Space Grotesk (SIL OFL 1.1).
