package com.asmitlabs.foyer

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.util.zip.ZipInputStream

/** What to look for: the video's title and episode, its OpenSubtitles hash when we could read it, and languages. */
data class SubQuery(
    val title: String,
    val year: Int?,
    val season: Int?,
    val episode: Int?,
    val hash: String?,
    val languages: List<String>,
)

data class SubResult(
    val provider: String,
    val id: String,
    val lang: String,
    val release: String,
    /** True when OpenSubtitles matched the file's hash: made for this exact file, so in sync. */
    val exact: Boolean,
    val hearingImpaired: Boolean,
    val downloads: Int,
)

/** The provider's daily download limit is used up. */
class SubLimitReached(message: String) : IOException(message)

interface SubProvider {
    val name: String
    suspend fun search(q: SubQuery): List<SubResult>

    /** The subtitle's file name and contents. */
    suspend fun download(r: SubResult, q: SubQuery): Pair<String, ByteArray>
}

private val JSON = "application/json".toMediaType()

private fun userAgent() = "Foyer v${BuildConfig.VERSION_NAME}"

private fun readSmall(r: okhttp3.Response): ByteArray {
    val b = r.body?.bytes() ?: throw IOException("Empty response")
    if (b.size > SubCache.MAX_BYTES * 4) throw IOException("Subtitle download is too big")
    return b
}

/**
 * OpenSubtitles.com REST API. Works with just the app's API key (a few downloads a day per IP);
 * signing in to your own OpenSubtitles account raises the daily download limit.
 */
class OpenSubtitles(ctx: Context) : SubProvider {
    override val name = "OpenSubtitles"
    private val prefs = ctx.applicationContext.getSharedPreferences("foyer", Context.MODE_PRIVATE)

    private fun base(): String = prefs.getString(PREF_BASE, null)?.takeIf { it.isNotBlank() }?.let { "https://$it/api/v1" } ?: "https://api.opensubtitles.com/api/v1"

    private fun request(url: okhttp3.HttpUrl): Request.Builder = Request.Builder().url(url)
        .header("Api-Key", BuildConfig.OPENSUBTITLES_KEY)
        .header("User-Agent", userAgent())
        .header("Accept", "application/json")
        .apply { prefs.getString(PREF_TOKEN, null)?.let { header("Authorization", "Bearer $it") } }

    override suspend fun search(q: SubQuery): List<SubResult> = withContext(Dispatchers.IO) {
        // The exact-file match first; then by title and episode.
        val byHash = if (q.hash != null) find(q) { it.addQueryParameter("moviehash", q.hash) } else emptyList()
        if (byHash.isNotEmpty()) return@withContext byHash
        find(q) { b ->
            b.addQueryParameter("query", q.title)
            q.season?.let { b.addQueryParameter("season_number", it.toString()) }
            q.episode?.let { b.addQueryParameter("episode_number", it.toString()) }
            if (q.season == null) q.year?.let { b.addQueryParameter("year", it.toString()) }
        }
    }

    private fun find(q: SubQuery, params: (okhttp3.HttpUrl.Builder) -> Unit): List<SubResult> {
        val b = "${base()}/subtitles".toHttpUrl().newBuilder()
        params(b)
        if (q.languages.isNotEmpty()) b.addQueryParameter("languages", q.languages.sorted().joinToString(","))
        // OpenSubtitles asks for parameters in alphabetical order (it caches by URL).
        val built = b.build()
        val sorted = built.newBuilder().query(null).apply {
            for (n in built.queryParameterNames.sorted()) built.queryParameterValues(n).forEach { v -> addQueryParameter(n, v) }
        }.build()
        Http.client.newCall(request(sorted).build()).execute().use { r ->
            if (!r.isSuccessful) throw IOException("OpenSubtitles returned ${r.code}")
            val data = JSONObject(r.body?.string().orEmpty()).optJSONArray("data") ?: return emptyList()
            return (0 until data.length()).mapNotNull { i ->
                val a = data.getJSONObject(i).optJSONObject("attributes") ?: return@mapNotNull null
                val file = a.optJSONArray("files")?.optJSONObject(0) ?: return@mapNotNull null
                SubResult(
                    provider = name,
                    id = file.optLong("file_id").toString(),
                    lang = a.optString("language"),
                    release = a.optString("release").ifEmpty { file.optString("file_name") },
                    exact = a.optBoolean("moviehash_match", false),
                    hearingImpaired = a.optBoolean("hearing_impaired", false),
                    downloads = a.optInt("download_count"),
                )
            }.sortedWith(compareByDescending<SubResult> { it.exact }.thenByDescending { it.downloads })
        }
    }

    override suspend fun download(r: SubResult, q: SubQuery): Pair<String, ByteArray> = withContext(Dispatchers.IO) {
        val body = JSONObject().put("file_id", r.id.toLong()).toString().toRequestBody(JSON)
        val req = request("${base()}/download".toHttpUrl()).post(body).build()
        val (link, fileName) = Http.client.newCall(req).execute().use { resp ->
            val text = resp.body?.string().orEmpty()
            val j = runCatching { JSONObject(text) }.getOrNull()
            if (resp.code == 401 && prefs.contains(PREF_TOKEN)) {
                prefs.edit().remove(PREF_TOKEN).apply()
                throw IOException("Your OpenSubtitles sign-in expired. Sign in again in More.")
            }
            if (resp.code == 406 || resp.code == 429 || (j != null && j.has("remaining") && j.optInt("remaining", 1) < 0)) {
                val reset = j?.optString("reset_time").orEmpty()
                throw SubLimitReached("OpenSubtitles' daily download limit is used up" + if (reset.isNotEmpty()) " (resets in $reset)" else "")
            }
            if (!resp.isSuccessful || j == null) throw IOException("OpenSubtitles returned ${resp.code}")
            j.optString("link") to j.optString("file_name").ifEmpty { "subtitle.srt" }
        }
        if (!link.startsWith("https://")) throw IOException("OpenSubtitles sent no download link")
        val bytes = Http.client.newCall(Request.Builder().url(link).header("User-Agent", userAgent()).build()).execute().use { resp ->
            if (!resp.isSuccessful) throw IOException("OpenSubtitles returned ${resp.code}")
            readSmall(resp)
        }
        fileName to bytes
    }

    /** Signs in to the user's own OpenSubtitles account. Only the session token is kept, never the password. */
    suspend fun signIn(username: String, password: String) = withContext(Dispatchers.IO) {
        val body = JSONObject().put("username", username).put("password", password).toString().toRequestBody(JSON)
        val req = Request.Builder().url("https://api.opensubtitles.com/api/v1/login")
            .header("Api-Key", BuildConfig.OPENSUBTITLES_KEY).header("User-Agent", userAgent())
            .header("Accept", "application/json").post(body).build()
        Http.client.newCall(req).execute().use { r ->
            val j = runCatching { JSONObject(r.body?.string().orEmpty()) }.getOrNull()
            if (!r.isSuccessful || j == null || j.optString("token").isEmpty()) {
                throw IOException(if (r.code == 401) "Wrong OpenSubtitles username or password" else "OpenSubtitles sign-in failed (${r.code})")
            }
            prefs.edit()
                .putString(PREF_TOKEN, j.getString("token"))
                .putString(PREF_USER, username)
                .putString(PREF_BASE, j.optString("base_url").substringAfter("://").substringBefore('/').takeIf { it.endsWith("opensubtitles.com") }.orEmpty())
                .apply()
        }
    }

    fun signOut() {
        prefs.edit().remove(PREF_TOKEN).remove(PREF_USER).remove(PREF_BASE).apply()
    }

    companion object {
        const val PREF_TOKEN = "os_token"
        const val PREF_USER = "os_user"
        private const val PREF_BASE = "os_base"
        val available: Boolean get() = BuildConfig.OPENSUBTITLES_KEY.isNotEmpty()
    }
}

/** SubDL: a large free catalogue, searched by title and episode (it has no file-hash matching). */
class SubDl : SubProvider {
    override val name = "SubDL"

    override suspend fun search(q: SubQuery): List<SubResult> = withContext(Dispatchers.IO) {
        val b = "https://api.subdl.com/api/v1/subtitles".toHttpUrl().newBuilder()
            .addQueryParameter("api_key", BuildConfig.SUBDL_KEY)
            .addQueryParameter("film_name", q.title)
            .addQueryParameter("type", if (q.season != null) "tv" else "movie")
            .addQueryParameter("subs_per_page", "30")
            .addQueryParameter("client", "custom_integration")
        q.season?.let { b.addQueryParameter("season_number", it.toString()) }
        q.episode?.let { b.addQueryParameter("episode_number", it.toString()) }
        if (q.season == null) q.year?.let { b.addQueryParameter("year", it.toString()) }
        if (q.languages.isNotEmpty()) b.addQueryParameter("languages", q.languages.joinToString(",") { it.uppercase() })
        val req = Request.Builder().url(b.build()).header("User-Agent", userAgent()).build()
        Http.client.newCall(req).execute().use { r ->
            if (r.code == 429) throw SubLimitReached("SubDL's daily limit is used up")
            if (!r.isSuccessful) throw IOException("SubDL returned ${r.code}")
            val j = JSONObject(r.body?.string().orEmpty())
            if (!j.optBoolean("status", false)) return@use emptyList()
            val subs = j.optJSONArray("subtitles") ?: return@use emptyList()
            (0 until subs.length()).mapNotNull { i ->
                val s = subs.getJSONObject(i)
                val url = s.optString("url")
                // Only SubDL's own download paths, never a link to somewhere else.
                if (!url.startsWith("/subtitle/")) return@mapNotNull null
                SubResult(
                    provider = name,
                    id = url,
                    lang = s.optString("language").ifEmpty { s.optString("lang") },
                    release = s.optString("release_name").ifEmpty { s.optString("name") },
                    exact = false,
                    hearingImpaired = s.optBoolean("hi", false),
                    downloads = 0,
                )
            }
        }
    }

    override suspend fun download(r: SubResult, q: SubQuery): Pair<String, ByteArray> = withContext(Dispatchers.IO) {
        val req = Request.Builder().url("https://dl.subdl.com${r.id}").header("User-Agent", userAgent()).build()
        val zip = Http.client.newCall(req).execute().use { resp ->
            if (resp.code == 429) throw SubLimitReached("SubDL's daily download limit is used up")
            if (!resp.isSuccessful) throw IOException("SubDL returned ${resp.code}")
            readSmall(resp)
        }
        // SubDL sends a zip: take this episode's file from it, or the first subtitle in it.
        val entries = LinkedHashMap<String, ByteArray>()
        ZipInputStream(zip.inputStream()).use { z ->
            var total = 0L
            while (true) {
                val e = z.nextEntry ?: break
                if (e.isDirectory || !isSubtitleName(e.name)) continue
                val out = ByteArrayOutputStream()
                val buf = ByteArray(16 * 1024)
                while (true) {
                    val n = z.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    total += n
                    if (out.size() > SubCache.MAX_BYTES || total > SubCache.MAX_BYTES * 8) throw IOException("Subtitle zip is too big")
                }
                entries[e.name] = out.toByteArray()
            }
        }
        val pick = pickZipEntry(entries.keys.toList(), q.season, q.episode) ?: throw IOException("The SubDL zip had no subtitle file in it")
        pick.substringAfterLast('/') to entries.getValue(pick)
    }

    companion object {
        val available: Boolean get() = BuildConfig.SUBDL_KEY.isNotEmpty()
    }
}

/** OpenSubtitles first; SubDL when OpenSubtitles finds nothing, fails, or its daily limit is used up. */
object SubSearch {
    val available: Boolean get() = OpenSubtitles.available || SubDl.available

    fun providers(ctx: Context): List<SubProvider> = listOfNotNull(
        OpenSubtitles(ctx).takeIf { OpenSubtitles.available },
        SubDl().takeIf { SubDl.available },
    )

    /** Results from the first provider that has any, and a note about any provider that failed on the way. */
    suspend fun search(ctx: Context, q: SubQuery, skip: Set<String> = emptySet()): Pair<List<SubResult>, String> {
        val notes = ArrayList<String>()
        for (p in providers(ctx)) {
            if (p.name in skip) continue
            try {
                val r = p.search(q)
                if (r.isNotEmpty()) return r to notes.joinToString(" ")
                notes += "${p.name} found nothing."
            } catch (e: Exception) {
                notes += (e.message ?: "${p.name} failed.").let { if (it.endsWith(".")) it else "$it." }
            }
        }
        return emptyList<SubResult>() to notes.joinToString(" ")
    }

    fun provider(ctx: Context, name: String): SubProvider? = providers(ctx).firstOrNull { it.name == name }

    /** The OpenSubtitles hash of a saved file. */
    fun hashLocal(f: File): String? = runCatching {
        val size = f.length()
        if (size < HASH_CHUNK * 2) return null
        RandomAccessFile(f, "r").use { raf ->
            val head = ByteArray(HASH_CHUNK.toInt()).also { raf.readFully(it) }
            raf.seek(size - HASH_CHUNK)
            val tail = ByteArray(HASH_CHUNK.toInt()).also { raf.readFully(it) }
            openSubtitlesHash(size, head, tail)
        }
    }.getOrNull()

    /** The OpenSubtitles hash of a Drive file, from two small range requests. */
    suspend fun hashDrive(id: String, size: Long): String? = withContext(Dispatchers.IO) {
        if (size < HASH_CHUNK * 2) return@withContext null
        runCatching {
            val token = Auth.token()
            val head = DriveFiles.range(token, id, 0, HASH_CHUNK - 1)
            val tail = DriveFiles.range(token, id, size - HASH_CHUNK, size - 1)
            if (head.size.toLong() != HASH_CHUNK || tail.size.toLong() != HASH_CHUNK) null else openSubtitlesHash(size, head, tail)
        }.getOrNull()
    }
}
