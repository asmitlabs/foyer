# Subtitles on Android

## Files next to the video

`.srt`, `.ass`, `.ssa` and `.vtt` files in the same Drive folder load automatically when they match the video's name:

- `Show S01E02.srt`, `Show S01E02.en.srt`, `Show S01E02.eng.forced.ass`, `Show S01E02.Spanish.vtt`
- If the folder holds only one video, every subtitle file in it belongs to that video.
- `.hi` is read as Hindi, not hearing impaired. Use `.sdh` or `.cc` for that.

They are saved on the phone (`files/subs/<video id>/`), and downloaded videos bring them along, so they also work offline. If no subtitle is chosen yet and nothing is remembered for the show, Foyer picks the one in the phone's language, or the only one there is.

## Find subtitles online

Subtitles panel > **Find subtitles online**. OpenSubtitles is tried first, and SubDL is the fallback when OpenSubtitles finds nothing, fails, or its daily download limit is used up.

| | OpenSubtitles | SubDL |
|---|---|---|
| Build secret | `FOYER_OPENSUBTITLES_KEY` | `FOYER_SUBDL_KEY` |
| Match | File hash first (gives subtitles in sync), then title + season/episode | Title + season/episode |
| Downloads | About 5 a day per IP without an account, 10+ with a free account, more with VIP | 300 a day per IP without a key; free API keys get 2,000 requests a day |
| Account | Optional: More > Sign in to OpenSubtitles (only the session token is kept) | None |

Each provider is hidden when its key is missing, and the whole feature is hidden when both are missing. Languages searched: the show's remembered subtitle language, then the phone's languages, at most three. Picked files are saved like the ones from Drive.

The hash comes from two 64 KB range requests to Drive (or the downloaded file), never the whole video. OpenSubtitles receives the hash, the title, season, episode and languages; SubDL receives the title, season, episode and languages.

Limits are from the providers' own pages in December 2026 and can change.
