package com.asmitlabs.foyer

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.TimeUnit

data class Item(
    val id: String,
    val name: String,
    val mime: String,
    val size: Long,
    val modified: String,
    val section: String = "",
) {
    val isDir: Boolean get() = mime == "application/vnd.google-apps.folder"
    val isVideo: Boolean
        get() = mime.startsWith("video/") || name.substringAfterLast('.', "").lowercase() in VIDEO_EXT

    companion object {
        val VIDEO_EXT = setOf("mkv", "mp4", "avi", "mov", "m4v", "webm", "ts", "wmv", "flv", "mpg", "mpeg", "m2ts")
    }
}

object Http {
    val client: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(20, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .followRedirects(true)
        .build()
}

/** Read-only access to the signed-in user's Google Drive. */
object Drive {
    private const val FIELDS =
        "nextPageToken,files(id,name,mimeType,size,modifiedTime,shortcutDetails(targetId,targetMimeType))"
    private const val FOLDER = "application/vnd.google-apps.folder"
    private const val SHORTCUT = "application/vnd.google-apps.shortcut"

    private fun get(url: String, token: String): String {
        val req = Request.Builder().url(url).header("Authorization", "Bearer $token").build()
        Http.client.newCall(req).execute().use { r ->
            val body = r.body?.string().orEmpty()
            if (!r.isSuccessful) {
                val msg = runCatching { JSONObject(body).getJSONObject("error").getString("message") }.getOrNull()
                throw IOException("Google Drive said: ${msg ?: r.code.toString()}")
            }
            return body
        }
    }

    private fun parse(json: JSONObject, section: String): List<Item> {
        val files = json.optJSONArray("files") ?: return emptyList()
        return (0 until files.length()).map { i ->
            val f = files.getJSONObject(i)
            var id = f.getString("id")
            var mime = f.optString("mimeType")
            if (mime == SHORTCUT) {
                f.optJSONObject("shortcutDetails")?.let {
                    id = it.optString("targetId", id)
                    mime = it.optString("targetMimeType", mime)
                }
            }
            Item(id, f.optString("name"), mime, f.optString("size", "-1").toLongOrNull() ?: -1, f.optString("modifiedTime"), section)
        }
    }

    private fun list(token: String, query: String, section: String = ""): List<Item> {
        val out = ArrayList<Item>()
        var page: String? = null
        do {
            val url = "https://www.googleapis.com/drive/v3/files".toHttpUrl().newBuilder()
                .addQueryParameter("q", query)
                .addQueryParameter("fields", FIELDS)
                .addQueryParameter("pageSize", "1000")
                .addQueryParameter("orderBy", "folder,name")
                .addQueryParameter("supportsAllDrives", "true")
                .addQueryParameter("includeItemsFromAllDrives", "true")
                .apply { page?.let { addQueryParameter("pageToken", it) } }
                .build().toString()
            val json = JSONObject(get(url, token))
            out += parse(json, section)
            page = json.optString("nextPageToken").ifEmpty { null }
        } while (page != null)
        return out
    }

    private fun esc(s: String) = s.replace("\\", "\\\\").replace("'", "\\'")

    suspend fun children(token: String, folderId: String): List<Item> = withContext(Dispatchers.IO) {
        list(token, "'${esc(folderId)}' in parents and trashed = false")
    }

    /** The home screen: chosen libraries, suggested folders, folders shared with you, and the whole Drive. */
    suspend fun home(token: String, libraries: List<Pair<String, String>>): List<Item> = withContext(Dispatchers.IO) {
        val out = ArrayList<Item>()
        val seen = HashSet<String>()
        fun add(i: Item) {
            if (seen.add(i.id)) out += i
        }
        libraries.forEach { add(Item(it.first, it.second, FOLDER, -1, "", "Your library")) }
        val words = listOf("movie", "film", "tv", "series", "show", "anime")
        val q = words.joinToString(" or ") { "name contains '$it'" }
        runCatching { list(token, "mimeType = '$FOLDER' and trashed = false and 'me' in owners and ($q)", "Suggested") }
            .getOrDefault(emptyList()).forEach { add(it.copy(section = "Suggested")) }
        runCatching { list(token, "sharedWithMe = true and mimeType = '$FOLDER' and trashed = false", "Shared with you") }
            .getOrDefault(emptyList()).forEach { add(it.copy(section = "Shared with you")) }
        add(Item("root", "Browse my whole Drive", FOLDER, -1, "", "My Drive"))
        out
    }
}
