package com.asmitlabs.foyer

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import org.json.JSONObject

data class Guess(val title: String, val year: Int?, val episode: Boolean)

data class Meta(
    val title: String,
    val year: String,
    val overview: String,
    val rating: Double,
    val poster: String,
    val kind: String,
) {
    fun toJson(): String = JSONObject()
        .put("title", title).put("year", year).put("overview", overview)
        .put("rating", rating).put("poster", poster).put("kind", kind).toString()

    companion object {
        fun fromJson(s: String): Meta? = runCatching {
            val j = JSONObject(s)
            Meta(j.getString("title"), j.optString("year"), j.optString("overview"), j.optDouble("rating", 0.0), j.optString("poster"), j.optString("kind"))
        }.getOrNull()
    }
}

object MetaTools {
    private val STOP = setOf(
        "1080p", "720p", "2160p", "480p", "4k", "uhd", "web", "webrip", "web-dl", "webdl", "bluray", "blu-ray", "bdrip", "brrip",
        "hdrip", "dvdrip", "x264", "x265", "h264", "h265", "hevc", "avc", "aac", "ac3", "dts", "ddp5", "hdr", "hdr10", "10bit",
        "remux", "proper", "repack", "extended", "unrated", "dual", "multi", "nf", "amzn", "hmax", "dsnp", "yify", "yts", "rarbg",
        "fitgirl", "complete", "season", "seasons",
    )
    private val GENERIC = setOf(
        "season", "seasons", "series", "specials", "special", "extras", "extra", "featurettes", "bonus", "sample", "subs", "subtitles", "disc", "cd",
    )

    private fun year(t: String): Int? = if (t.length == 4 && t.all { it.isDigit() }) t.toInt().takeIf { it in 1900..2099 } else null

    /** 0 = not a season marker, 1 = "S01", 2 = "S01E02". */
    private fun seasonKind(t: String): Int {
        val l = t.lowercase()
        if (l.length < 2 || l[0] != 's') return 0
        var i = 1
        while (i < l.length && l[i].isDigit()) i++
        if (i == 1) return 0
        if (i == l.length) return 1
        if (l[i] != 'e') return 0
        i++
        val e0 = i
        while (i < l.length && l[i].isDigit()) i++
        return if (i > e0 && i == l.length) 2 else 0
    }

    private fun tokens(name: String, isFile: Boolean): List<String> {
        var s = name
        if (isFile) {
            val i = s.lastIndexOf('.')
            if (i >= 0 && s.length - i <= 6) s = s.substring(0, i)
        }
        return s.map { if (it in ".()[]{}_") ' ' else it }.joinToString("").split(Regex("\\s+")).filter { it.isNotEmpty() }
    }

    fun guess(name: String, isFile: Boolean): Guess {
        val t = tokens(name, isFile)
        val episode = t.any { seasonKind(it) == 2 }
        var stop = t.size
        for (i in t.indices) {
            if (i == 0) continue
            if (year(t[i]) != null || seasonKind(t[i]) > 0 || t[i].lowercase() in STOP) {
                stop = i
                break
            }
        }
        val title = t.subList(0, stop).joinToString(" ").trim('-', ' ')
        val y = t.subList(stop, t.size).firstNotNullOfOrNull { year(it) }
        return Guess(title, y, episode)
    }

    fun key(g: Guess) = g.title.lowercase() + "|" + (g.year?.toString() ?: "")

    /** "Season 3", "S02", "Specials", "Featurettes": parts of a show, not titles. */
    fun isGeneric(name: String): Boolean {
        val first = tokens(name, false).firstOrNull()?.lowercase()?.takeWhile { it.isLetterOrDigit() } ?: return false
        return first in GENERIC || seasonKind(first) > 0
    }

    /** A TV show's own folder (its name carries a season marker). */
    fun isShowFolder(name: String): Boolean =
        tokens(name, false).any { seasonKind(it) > 0 || it.lowercase() == "season" || it.lowercase() == "seasons" }

    suspend fun lookup(g: Guess): Meta? = withContext(Dispatchers.IO) {
        if (BuildConfig.TMDB_KEY.isEmpty() || g.title.length < 2) return@withContext null
        val url = "https://api.themoviedb.org/3/search/multi".toHttpUrl().newBuilder()
            .addQueryParameter("api_key", BuildConfig.TMDB_KEY)
            .addQueryParameter("query", g.title)
            .addQueryParameter("include_adult", "false")
            .build()
        Http.client.newCall(Request.Builder().url(url).build()).execute().use { r ->
            if (!r.isSuccessful) throw java.io.IOException("TMDB ${r.code}")
            val arr = JSONObject(r.body?.string().orEmpty()).optJSONArray("results") ?: return@withContext null
            val hits = (0 until arr.length()).map { arr.getJSONObject(it) }.filter {
                it.optString("media_type") == "movie" || it.optString("media_type") == "tv"
            }
            fun yearOf(j: JSONObject) = (j.optString("release_date").ifEmpty { j.optString("first_air_date") }).take(4)
            val pick = (if (g.year != null) hits.firstOrNull { yearOf(it) == g.year.toString() } else null) ?: hits.firstOrNull()
                ?: return@withContext null
            Meta(
                title = pick.optString("title").ifEmpty { pick.optString("name") },
                year = yearOf(pick),
                overview = pick.optString("overview"),
                rating = pick.optDouble("vote_average", 0.0),
                poster = pick.optString("poster_path").takeIf { it.isNotEmpty() && it != "null" }?.let { "https://image.tmdb.org/t/p/w342$it" } ?: "",
                kind = pick.optString("media_type"),
            )
        }
    }
}
