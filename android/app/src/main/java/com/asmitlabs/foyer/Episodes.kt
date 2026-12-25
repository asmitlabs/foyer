package com.asmitlabs.foyer

/** Plain Kotlin helpers for series: episode order, the next episode and per-show track choices. Unit tested. */

/** Season and episode from a file name: "Show.S01E02.mkv" or "Show 1x02.mkv" give 1 to 2. */
fun episodeNumber(name: String): Pair<Int, Int>? {
    Regex("""(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]?e(\d{1,4})""").find(name)?.let {
        return it.groupValues[1].toInt() to it.groupValues[2].toInt()
    }
    Regex("""(?:^|[^0-9])(\d{1,2})x(\d{2,3})(?:[^0-9]|$)""").find(name)?.let {
        return it.groupValues[1].toInt() to it.groupValues[2].toInt()
    }
    return null
}

/** Compares names with digit runs as numbers, so "Episode 2" comes before "Episode 10". */
fun naturalCompare(a: String, b: String): Int {
    val x = a.lowercase()
    val y = b.lowercase()
    var i = 0
    var j = 0
    while (i < x.length && j < y.length) {
        if (x[i].isDigit() && y[j].isDigit()) {
            val si = i
            val sj = j
            while (i < x.length && x[i].isDigit()) i++
            while (j < y.length && y[j].isDigit()) j++
            val ni = x.substring(si, i).trimStart('0')
            val nj = y.substring(sj, j).trimStart('0')
            if (ni.length != nj.length) return ni.length - nj.length
            val c = ni.compareTo(nj)
            if (c != 0) return c
        } else {
            if (x[i] != y[j]) return x[i] - y[j]
            i++
            j++
        }
    }
    return (x.length - i) - (y.length - j)
}

/** The folder's videos in watching order: by season and episode when every name has them, else by name. */
fun episodeOrder(items: List<Item>): List<Item> {
    val videos = items.filter { it.isVideo && !it.isDir }
    val numbers = videos.map { episodeNumber(it.name) }
    return if (videos.isNotEmpty() && numbers.all { it != null }) {
        videos.zip(numbers).sortedWith(compareBy({ it.second!!.first }, { it.second!!.second }, { it.first.name })).map { it.first }
    } else {
        videos.sortedWith { a, b -> naturalCompare(a.name, b.name) }
    }
}

/** The video after [currentId] in [items], or null at the end of the folder (or when it isn't there). */
fun nextEpisode(currentId: String, items: List<Item>): Item? {
    val order = episodeOrder(items)
    val i = order.indexOfFirst { it.id == currentId }
    return if (i < 0) null else order.getOrNull(i + 1)
}

/** The track to choose for a remembered language, or null when this file has none in it. */
fun pickTrack(tracks: List<Track>, kind: TrackKind, lang: String): Int? {
    if (lang.isBlank()) return null
    val want = languageName(lang).ifEmpty { lang }
    return tracks.firstOrNull { it.kind == kind && (it.lang.equals(lang, true) || languageName(it.lang) == want) }?.id
}

fun langKey(folderId: String) = "lang:$folderId"
