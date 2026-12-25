package com.asmitlabs.foyer

import java.util.Locale

/** Plain Kotlin rules for offline downloads. No Android classes here so they can be unit tested. */

const val PREF_DL_WIFI_ONLY = "dl_wifi_only"
const val PREF_DL_AFTER = "dl_after"

/** What happens to a download once it has been watched. */
enum class AfterWatch(val key: String, val label: String) {
    Keep("keep", "Keep"),
    Ask("ask", "Ask me"),
    Delete("delete", "Delete"),
    ;

    companion object {
        fun of(key: String?): AfterWatch = entries.firstOrNull { it.key == key } ?: Ask
    }
}

enum class DlStatus(val label: String) {
    Queued("Waiting to download"),
    Running("Downloading"),
    Paused("Paused"),
    WaitingNetwork("Waiting for network"),
    WaitingWifi("Waiting for Wi-Fi"),
    StorageFull("Storage full"),
    Failed("Failed"),
    Done("Downloaded"),
    ;

    /** Statuses the download service picks up by itself. */
    val pending: Boolean get() = this == Queued || this == Running || this == WaitingNetwork || this == WaitingWifi
}

/** Space always left for the phone itself: 1 GB, or 5% of the disk on small phones. */
fun storageReserve(totalBytes: Long): Long = minOf(1L shl 30, maxOf(totalBytes, 0L) / 20)

/** Bytes still free for new downloads after the reserve and what the queue still has to fetch. */
fun roomForDownloads(freeBytes: Long, totalBytes: Long, stillNeeded: Long): Long =
    freeBytes - storageReserve(totalBytes) - maxOf(stillNeeded, 0L)

/**
 * Whether a session counts as having watched the video, for deleting the download.
 * It must reach the last 30 seconds, and at least half of what was left when the session started
 * must have actually played, so seeking straight to the end never counts.
 */
fun watchedEnough(played: Double, startPos: Double, endPos: Double, duration: Double, reachedEnd: Boolean): Boolean {
    if (duration <= 0 || played.isNaN()) return false
    if (!reachedEnd && endPos <= duration - 30.0) return false
    val left = (duration - maxOf(startPos, 0.0)).coerceAtLeast(0.0)
    return played >= left * 0.5
}

/** "bytes 100-199/5000" gives 100 and 5000. Either part is null when missing or "*". */
fun parseContentRange(header: String?): Pair<Long?, Long?> {
    val m = Regex("""bytes\s+(\d+)-\d+/(\d+|\*)""").find(header ?: "") ?: return null to null
    return m.groupValues[1].toLongOrNull() to m.groupValues[2].toLongOrNull()
}

/** The download's file name: the Drive id keeps two "S01E01.mkv" from different folders apart. */
fun localFileName(id: String, name: String): String {
    require(Regex("^[A-Za-z0-9_-]+$").matches(id)) { "Unexpected file id" }
    val ext = name.substringAfterLast('.', "").lowercase()
    val safe = if (ext.length in 1..5 && ext.all { it.isLetterOrDigit() }) ext else "bin"
    return "$id.$safe"
}

fun humanBytes(b: Long): String = when {
    b < 0 -> ""
    b >= 1_073_741_824 -> String.format(Locale.US, "%.2f GB", b / 1_073_741_824.0)
    b >= 1_048_576 -> String.format(Locale.US, "%.1f MB", b / 1_048_576.0)
    b >= 1024 -> "${b / 1024} KB"
    else -> "$b B"
}

fun progressPercent(bytes: Long, size: Long): Int = if (size <= 0) 0 else (bytes * 100 / size).toInt().coerceIn(0, 100)
