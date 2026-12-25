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
