# Downloads on Windows

Foyer can save Drive videos to this PC so they play with no internet, like the Android app
(`docs/downloads-android.md`). Drive libraries are often hundreds of GB, so storage use is always shown and nothing is
deleted without the user's choice.

## How it works

- **Where files go:** `Videos\Foyer` in the user's profile, or another folder set on the Downloads screen. New
  downloads go to the new folder; saved ones stay where they are. **Open folder** shows them in Explorer.
- **File names** are the Drive file id plus the original extension, so two `S01E01.mkv` from different folders never
  collide.
- **Engine:** `src/downloads.rs`, one background thread, one file at a time. It writes `<name>.part` and renames it
  only when the byte count matches Drive's size.
- **State** lives in `%APPDATA%\foyer\downloads.json` (written to a temporary file and renamed), so the queue survives
  Foyer being closed. Unfinished downloads continue the next time Foyer opens.
- **Playback:** a finished download plays from the file, in the built-in SDR and HDR players and in external players.
  Resume positions are keyed by Drive id, so they carry over between streaming and offline.
- **After watching** (Downloads screen): *Keep it*, *Ask me* (default) or *Delete it*.

## Edge cases

| Case | What happens |
|---|---|
| Not enough space | Checked before queueing: the files plus everything already queued must fit in free space minus a reserve (1 GB, or 5% of the disk if smaller). Otherwise the dialog says how much is needed and how much is free, and Download is greyed out. |
| Space runs out mid-download | Free space is re-checked every 64 MB and "disk full" write errors are caught. The download pauses as *Storage full*, the partial file is kept, Resume continues. |
| Unknown file size | The dialog says Drive does not report the size; the checks during the download still apply. |
| Download a whole season | Right-click a folder: *Download videos in this folder*. The dialog shows the count and total size. Only that folder's own videos are added, not sub-folders. |
| Same file twice | Ignored; the existing entry stays. |
| Foyer closed or the PC restarted | The queue is on disk and the `.part` file is kept; it continues when Foyer opens. |
| Network drops | The download shows *Waiting for network* and retries (5 s, doubling to 1 min), continuing from the same byte with a `Range` request. |
| Sign-in token expires (they last an hour) | A 401 gets a fresh token once before failing. |
| Drive refuses (quota exceeded, file deleted, no access) | The entry fails with Drive's own message and a Retry button. |
| Server ignores the range, or the file changed on Drive | A `200` reply to a ranged request, or a total size different from Drive's, restarts that file from zero instead of stitching two versions together. |
| Finished file is the wrong size | It stays as `.part` and fails with *Download incomplete*. |
| File deleted in Explorer | The video streams instead, and the Downloads screen shows *Missing* with Download again. |
| Delete while downloading | Cancels the transfer and removes the partial file once the download thread lets go of it. |
| Delete a download that is playing | Windows keeps playing files locked, so "after watching" waits until the player closes. |
| Skipping to the end | A video only counts as watched for deleting when it reached the last 30 seconds **and** at least half of what was left when that session started was really played (seeks don't count). |
| "Ask me" | After the player closes, Foyer offers Delete or Keep with the size it frees. *Delete watched* on the Downloads screen clears all watched downloads at once. |
| Signing out | If this account has downloads, Foyer asks whether to delete or keep them. Kept downloads belong to that account and only show when it signs in again. |
| Offline at launch | Foyer stays signed in; the library shows Drive's error, and Downloads still plays everything saved. |

## Left out on purpose

- **Parallel downloads.** One at a time keeps the Drive quota and disk use predictable.
- **Noticing that a file changed on Drive after it finished.** The saved copy keeps playing; delete it and download again.
- **Moving saved downloads when the folder changes.**
