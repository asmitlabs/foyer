package com.asmitlabs.foyer

import java.util.Locale

/** Plain Kotlin helpers for the built-in player. No Android classes here so they can be unit tested. */

/** 75 -> "1:15", 3725 -> "1:02:05". Bad input shows 0:00. */
fun formatTime(seconds: Double): String {
    if (seconds.isNaN() || seconds.isInfinite() || seconds < 0) return "0:00"
    val t = seconds.toLong()
    val h = t / 3600
    val m = (t % 3600) / 60
    val s = t % 60
    return if (h > 0) String.format(Locale.US, "%d:%02d:%02d", h, m, s) else String.format(Locale.US, "%d:%02d", m, s)
}

/** Where a relative seek lands, kept inside the video. A zero duration means "unknown length". */
fun seekTarget(pos: Double, duration: Double, delta: Double): Double {
    val t = pos + delta
    return if (duration > 0) t.coerceIn(0.0, duration) else maxOf(0.0, t)
}

val SPEEDS = listOf(0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0)

fun speedLabel(speed: Double): String {
    val s = String.format(Locale.US, "%.2f", speed).trimEnd('0').trimEnd('.')
    return "$s\u00D7"
}

/** Position to resume from, or null to start from the beginning (barely started, or nearly finished). */
fun resumeStart(saved: Double, duration: Double): Double? {
    if (saved.isNaN() || saved < 10.0) return null
    if (duration > 0 && saved > duration - 30.0) return null
    return saved
}

/** Whether a position is worth saving. Near the end we clear the saved spot instead. */
fun shouldClearResume(pos: Double, duration: Double): Boolean = duration > 0 && pos > duration - 30.0

enum class TrackKind { Audio, Sub }

data class Track(
    val id: Int,
    val kind: TrackKind,
    val title: String,
    val lang: String,
    val codec: String,
    val channels: Int,
    val selected: Boolean,
    val external: Boolean,
)

private val LANGS = mapOf(
    "en" to "English", "eng" to "English", "hi" to "Hindi", "hin" to "Hindi", "es" to "Spanish", "spa" to "Spanish",
    "fr" to "French", "fre" to "French", "fra" to "French", "de" to "German", "ger" to "German", "deu" to "German",
    "it" to "Italian", "ita" to "Italian", "pt" to "Portuguese", "por" to "Portuguese", "ru" to "Russian", "rus" to "Russian",
    "ja" to "Japanese", "jpn" to "Japanese", "ko" to "Korean", "kor" to "Korean", "zh" to "Chinese", "zho" to "Chinese",
    "chi" to "Chinese", "ar" to "Arabic", "ara" to "Arabic", "ta" to "Tamil", "tam" to "Tamil", "te" to "Telugu",
    "tel" to "Telugu", "ml" to "Malayalam", "mal" to "Malayalam", "bn" to "Bengali", "ben" to "Bengali",
    "nl" to "Dutch", "dut" to "Dutch", "nld" to "Dutch", "tr" to "Turkish", "tur" to "Turkish", "pl" to "Polish", "pol" to "Polish",
    "sv" to "Swedish", "swe" to "Swedish", "th" to "Thai", "tha" to "Thai", "id" to "Indonesian", "ind" to "Indonesian",
)

fun languageName(code: String): String {
    if (code.isBlank() || code == "und") return ""
    return LANGS[code.lowercase()] ?: code.uppercase()
}

fun channelLabel(n: Int): String = when (n) {
    0 -> ""
    1 -> "mono"
    2 -> "stereo"
    6 -> "5.1"
    8 -> "7.1"
    else -> "${n}ch"
}

/** One line for a track picker row, e.g. "English - AC3 5.1" or "Director commentary". */
fun trackLabel(t: Track): String {
    val parts = mutableListOf<String>()
    val lang = languageName(t.lang)
    if (lang.isNotEmpty()) parts += lang
    if (t.title.isNotBlank() && !t.title.equals(lang, ignoreCase = true)) parts += t.title
    if (t.kind == TrackKind.Audio) {
        val tech = listOf(t.codec.uppercase(), channelLabel(t.channels)).filter { it.isNotEmpty() }.joinToString(" ")
        if (tech.isNotEmpty()) parts += tech
    } else {
        if (t.external) parts += "external"
    }
    return if (parts.isEmpty()) "Track ${t.id}" else parts.joinToString(" - ")
}

/**
 * Reads mpv's track-list through [get], which answers "track-list/N/field" with the property text
 * (or null when unavailable). Video and image tracks are skipped.
 */
fun parseTracks(count: Int, get: (String) -> String?): List<Track> {
    val out = ArrayList<Track>()
    for (i in 0 until count) {
        val kind = when (get("track-list/$i/type")) {
            "audio" -> TrackKind.Audio
            "sub" -> TrackKind.Sub
            else -> continue
        }
        val id = get("track-list/$i/id")?.toIntOrNull() ?: continue
        out += Track(
            id = id,
            kind = kind,
            title = get("track-list/$i/title").orEmpty(),
            lang = get("track-list/$i/lang").orEmpty(),
            codec = get("track-list/$i/codec").orEmpty(),
            channels = get("track-list/$i/demux-channel-count")?.toIntOrNull() ?: 0,
            selected = get("track-list/$i/selected") == "yes",
            external = get("track-list/$i/external") == "yes",
        )
    }
    return out
}

fun resumeKey(fileId: String) = "r:$fileId"

// ---- Player settings, shared with the library's More menu ----

const val PREF_PIP = "pip"
const val PREF_BACKGROUND = "bgplay"
const val PREF_SUB_SCALE = "subscale"

/** Subtitle text sizes offered in the player, as mpv sub-scale factors. */
val SUB_SCALES = listOf(0.6, 0.8, 1.0, 1.2, 1.4, 1.7, 2.0)

fun subScaleLabel(scale: Double): String = "${Math.round(scale * 100)}%"

/** A saved subtitle size, or the normal size when the saved value is missing or unreasonable. */
fun cleanSubScale(saved: Float): Double {
    val v = saved.toDouble()
    return if (v.isNaN() || v < 0.3 || v > 3.0) 1.0 else v
}

/**
 * The picture-in-picture window shape for a video of [width] x [height], or null while the size is unknown.
 * Android only accepts shapes between 1:2.39 and 2.39:1, so wider or taller videos are letterboxed a little.
 */
fun pipAspect(width: Long, height: Long): Pair<Int, Int>? {
    if (width <= 0 || height <= 0) return null
    val r = width.toDouble() / height
    return when {
        r > 2.38 -> 238 to 100
        r < 1 / 2.38 -> 100 to 238
        else -> width.toInt() to height.toInt()
    }
}

/** "23 min left" for the Continue watching row, or the position when the length is unknown. */
fun timeLeftLabel(pos: Long, duration: Long): String {
    if (duration <= 0) return "Stopped at ${formatTime(pos.toDouble())}"
    val left = maxOf(duration - pos, 0L)
    return if (left < 60) "Less than a minute left" else "${(left + 30) / 60} min left"
}
