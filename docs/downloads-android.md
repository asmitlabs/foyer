# Downloads on Android

Foyer's Android app can save Drive videos to the phone so they play with no internet.
Drive libraries are often hundreds of GB, so the design leans on making storage use obvious and on never surprising the user with a deletion.

## How it works

- **Where files go:** the app's own folder on the phone's main storage (`getExternalFilesDir(Movies)`, falling back to internal storage). No storage permission is needed, other apps can't browse it on Android 11+, and uninstalling Foyer or clearing its data removes the files.
- **File names** are the Drive file id plus the original extension, so two `S01E01.mkv` files from different folders never collide.
- **Engine:** `DownloadService`, a foreground service (`dataSync`) with a progress notification. One file downloads at a time; the rest wait in a queue. It writes to `<id>.part` and renames to the final name only after the byte count matches Drive's size.
- **State** lives in `downloads.json` in private storage, so the queue survives the app being killed.
- **Playback:** if a finished download exists, the built-in player plays the local file directly; the streaming proxy is not started. Resume positions are keyed by Drive id, so they carry over between streaming and offline.
- **After watching** (setting in More): *Keep*, *Ask me* (default), or *Delete automatically*.

## Edge cases

| Case | What happens |
|---|---|
| Not enough space for the file | Checked before queueing: the file's size plus everything already queued must fit in free space minus a reserve (1 GB, or 5% of the disk if smaller). Otherwise the download is refused and the dialog says how much is needed and how much is free. |
| Space runs out mid-download (other apps filled it) | Free space is re-checked every 64 MB, and `ENOSPC` write errors are caught. The download pauses as *Storage full*, the partial file is kept, and Resume continues once there is room. |
| Unknown file size | Drive normally reports a size for uploaded videos. If it doesn't, the dialog says the size is unknown and the space checks during the download still apply. |
| Download a whole season | Long-press a folder: *Download videos in this folder*. The dialog shows the count and the total size before anything starts. Only the folder's own videos are added (not sub-folders). |
| Same file queued twice | Ignored; the existing entry is kept. |
| App killed, phone restarted, or Android stops the service | The queue is on disk and the `.part` file is kept. Downloads continue the next time Foyer is opened (Android does not allow this kind of service to start itself at boot). |
| Android 15's 6-hour limit on `dataSync` services | `onTimeout` pauses the queue cleanly; it continues the next time the app is opened. |
| Network drops | The download waits as *Waiting for network* and continues from the same byte when a connection returns, using an HTTP `Range` request. |
| Mobile data | *Download over Wi-Fi only* is on by default (Drive videos are large). On a metered network the queue shows *Waiting for Wi-Fi*. |
| Google sign-in token expires mid-download (they last an hour) | Each reconnect asks for a fresh token; a 401 reconnects once with a new token before failing. |
| Drive refuses (download quota exceeded on a shared file, file deleted, no access) | The entry fails with Drive's own message and a Retry button. Retrying a deleted file fails again with the same message. |
| Server ignores the Range request, or the file changed on Drive since the partial download started | A `200` reply to a ranged request, or a total size different from the one recorded, restarts that file from zero instead of stitching two versions together. |
| Finished file is the wrong size | It stays as `.part` and the entry fails with *Download incomplete*. |
| User deletes the file with a file manager or cleaner app | The player checks the file exists; if not it streams instead, and the Downloads screen shows *Missing* with Download again. |
| Shared storage unmounted | Downloads fall back to internal storage; entries whose files are unreachable show as *Missing*. |
| Delete while downloading | Cancels the transfer and removes the partial file. |
| Delete a download that is playing | Not possible from the player; the Downloads screen is a separate screen. Auto-delete waits until the player closes. |
| Auto-delete after an accidental seek to the end | A video only counts as watched when it reached the last 30 seconds *and* at least half of what was left when this session started was actually played (seeks don't count). So skipping to the credits never deletes a file. |
| "Ask me" mode | At the end of a downloaded video the player offers Delete or Keep, with the size it frees. Watched downloads are also marked on the Downloads screen, with *Delete watched* to clear them in one go. |
| Signing out | If downloads exist, Foyer asks whether to delete them or keep them. Kept downloads stay tagged with the account that saved them and only show when that account is signed in again, so a second account on the same phone never sees them. |
| Streaming and downloading the same file at once | Both work; they are separate connections. |
| Notification permission denied | Downloads still run; progress is visible on the Downloads screen. |
| Offline at launch | The library can't load from Drive, but the Downloads button stays in the top bar and plays everything saved. |

## Left out on purpose

- **SD cards.** Many are FAT32 (4 GB file limit) and slow; only the phone's main storage is used.
- **Starting downloads at boot.** Android 15 forbids `dataSync` services from `BOOT_COMPLETED`; the queue resumes when the app opens.
- **Opening a download in another player app.** That needs a `FileProvider` share; *Play in another app* still streams over the network.
- **Noticing that a file changed on Drive after it finished downloading.** The saved copy keeps playing; delete it and download again to refresh.
- **Parallel downloads.** One at a time keeps the Drive quota and the phone's storage use predictable.
