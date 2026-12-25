# Subtitles on Windows

Matches the Android app (`docs/subtitles-android.md`).

## Files next to the video

`.srt`, `.ass`, `.ssa` and `.vtt` files in the same Drive folder load automatically when their name matches the
video: `Show S01E02.srt`, `Show S01E02.en.srt`, `Show S01E02.en.forced.ass`. If the folder holds only one video,
every subtitle file in it belongs to that video. mpv reads the language from the name (`.en.`), so a remembered
subtitle language for the show picks the right one. They stream through Foyer's local link like the video; they are
not downloaded with offline videos.

## Find subtitles online

**Find** next to Subtitles in the SDR player, and in the HDR player's bottom bar. OpenSubtitles is tried first; SubDL
is the fallback when OpenSubtitles finds nothing, fails, or its daily download limit is used up.

| | OpenSubtitles | SubDL |
|---|---|---|
| Build secret | `FOYER_OPENSUBTITLES_KEY` | `FOYER_SUBDL_KEY` |
| Match | File hash first (subtitles made for this exact file, so in sync), then title + season / episode (or year) | Title + season / episode (or year) |
| Account | Optional: **Subtitle account** at the bottom of the library. Only the session token is kept, in Windows Credential Manager | None |

Each provider is skipped when its key is missing, and Find is hidden when both are. Languages searched: the show's
remembered subtitle language, then Windows' language, then English (at most three).

The hash comes from two 64 KB range requests to Drive (or the downloaded file), never the whole video. The picked file
is saved in `%APPDATA%\foyer\subs\<video id>\`, added to the player and selected, and loads with that video from then
on (offline too). Picking one also becomes the show's remembered subtitle language.

`src/subs.rs` holds both providers, the zip reader for SubDL's downloads, the hash, and the background search used by
both players.
