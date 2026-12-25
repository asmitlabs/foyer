package com.asmitlabs.foyer

/** Plain Kotlin rules for subtitle files: matching them to a video, hashing, picking from a zip. Unit tested. */

val SUB_EXT = setOf("srt", "ass", "ssa", "vtt")

fun isSubtitleName(name: String) = name.substringAfterLast('.', "").lowercase() in SUB_EXT

/** A subtitle file found next to a video, with the language and flags read from its name. */
data class Sidecar(val item: Item, val lang: String, val forced: Boolean, val hi: Boolean)

// "hi" is left out on purpose: in file names it nearly always means Hindi, not hearing impaired.
private val FLAG_WORDS = setOf("forced", "sdh", "cc", "default", "full")

/**
 * Subtitle files that belong to [videoName]: same name before the extension, optionally followed by
 * a language and flags ("Show S01E02.en.srt", "Show S01E02.eng.forced.srt"). When the folder holds
 * only one video, every subtitle file in it belongs to that video.
 */
fun sidecarsFor(videoName: String, files: List<Item>): List<Sidecar> {
    val base = videoName.substringBeforeLast('.').lowercase()
    val videos = files.count { it.isVideo && !it.isDir }
    return files.filter { !it.isDir && isSubtitleName(it.name) }.mapNotNull { f ->
        val stem = f.name.substringBeforeLast('.')
        val low = stem.lowercase()
        val rest = when {
            low == base -> ""
            low.startsWith("$base.") || low.startsWith("${base}_") -> stem.substring(base.length + 1)
            videos <= 1 -> stem.substringAfterLast('.', "").takeIf { it.length in 2..3 || it.lowercase() in FLAG_WORDS }.orEmpty()
            else -> return@mapNotNull null
        }
        val tokens = rest.lowercase().split('.', '_', '-', ' ').filter { it.isNotEmpty() }
        val lang = tokens.firstOrNull { it !in FLAG_WORDS && it.length in 2..3 && it.all { c -> c.isLetter() } }
            ?: tokens.firstOrNull { languageCodeForName(it) != null }?.let { languageCodeForName(it) }
            ?: ""
        Sidecar(f, lang, "forced" in tokens, "sdh" in tokens || "cc" in tokens)
    }
}

/** "english" -> "en", for subtitle names that spell the language out. */
fun languageCodeForName(word: String): String? = when (word.lowercase()) {
    "english" -> "en"; "hindi" -> "hi"; "spanish" -> "es"; "french" -> "fr"; "german" -> "de"; "italian" -> "it"
    "portuguese" -> "pt"; "russian" -> "ru"; "japanese" -> "ja"; "korean" -> "ko"; "chinese" -> "zh"; "arabic" -> "ar"
    "tamil" -> "ta"; "telugu" -> "te"; "malayalam" -> "ml"; "bengali" -> "bn"; "dutch" -> "nl"; "turkish" -> "tr"
    "polish" -> "pl"; "swedish" -> "sv"; "thai" -> "th"; "indonesian" -> "id"
    else -> null
}

/** "Track title" for a sidecar in the Subtitles panel, e.g. "English (forced) - file". */
fun sidecarTitle(s: Sidecar): String {
    val parts = listOfNotNull(
        languageName(s.lang).ifEmpty { null },
        "forced".takeIf { s.forced },
        "SDH".takeIf { s.hi },
    )
    return if (parts.isEmpty()) s.item.name else parts.joinToString(", ")
}

/**
 * OpenSubtitles' "moviehash": the file size plus the 64-bit little-endian sums of the first and last 64 KB,
 * as 16 lowercase hex digits. [head] and [tail] are those two blocks.
 */
fun openSubtitlesHash(size: Long, head: ByteArray, tail: ByteArray): String {
    var h = size
    for (block in listOf(head, tail)) {
        var i = 0
        while (i + 8 <= block.size) {
            var word = 0L
            for (b in 7 downTo 0) word = (word shl 8) or (block[i + b].toLong() and 0xff)
            h += word
            i += 8
        }
    }
    return String.format(java.util.Locale.US, "%016x", h)
}

const val HASH_CHUNK = 65536L

/** From a zip of subtitles, the entry for this episode if the names say, else the first subtitle file. */
fun pickZipEntry(names: List<String>, season: Int?, episode: Int?): String? {
    val subs = names.filter { isSubtitleName(it) && !it.startsWith("__MACOSX") }
    if (season != null && episode != null) subs.firstOrNull { episodeNumber(it.substringAfterLast('/')) == (season to episode) }?.let { return it }
    return subs.firstOrNull()
}

/** Up to three languages to search in: the show's remembered one first, then the phone's, then English. */
fun searchLanguages(remembered: String, phone: List<String>): List<String> =
    (listOf(remembered) + phone + "en").map { twoLetter(it) }.filter { it.length == 2 }.distinct().take(3)

/** "eng" -> "en", "jpn" -> "ja": the two-letter codes subtitle sites search by. */
fun twoLetter(code: String): String {
    val c = code.lowercase().trim()
    if (c.length != 3) return c
    return languageCodeForName(languageName(c)) ?: c.take(2)
}
