package com.asmitlabs.foyer

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import java.io.File
import java.io.IOException

/**
 * Subtitle files saved on the phone, one folder per video (filesDir/subs/<video id>/).
 * Files from the Drive folder and from subtitle search land here, so they also load offline.
 */
object SubCache {
    const val MAX_BYTES = 5L * 1024 * 1024

    fun dir(ctx: Context, videoId: String): File {
        require(Regex("^[A-Za-z0-9_-]+$").matches(videoId)) { "Unexpected file id" }
        return File(ctx.filesDir, "subs/$videoId").also { it.mkdirs() }
    }

    fun files(ctx: Context, videoId: String): List<File> =
        runCatching { dir(ctx, videoId).listFiles()?.filter { it.isFile && isSubtitleName(it.name) }?.sortedBy { it.name } }.getOrNull().orEmpty()

    /** Where [name] is (or would be) saved for [videoId]. */
    fun fileFor(ctx: Context, videoId: String, name: String): File {
        val safe = name.replace(Regex("[^A-Za-z0-9._ -]"), "_").take(120).ifEmpty { "subtitle.srt" }
        return File(dir(ctx, videoId), safe)
    }

    fun save(ctx: Context, videoId: String, name: String, bytes: ByteArray): File =
        fileFor(ctx, videoId, name).also { it.writeBytes(bytes) }

    /** Copies the subtitle files next to [video] in its Drive folder into the cache, skipping ones already saved. */
    suspend fun fetchSidecars(ctx: Context, video: Item, folderItems: List<Item>) {
        val wanted = sidecarsFor(video.name, folderItems).filter { !fileFor(ctx, video.id, it.item.name).exists() }
        if (wanted.isEmpty()) return
        val token = Auth.token()
        for (s in wanted) {
            runCatching { save(ctx, video.id, s.item.name, DriveFiles.bytes(token, s.item.id)) }
        }
    }

    fun clear(ctx: Context, videoId: String) {
        runCatching { dir(ctx, videoId).deleteRecursively() }
    }
}

object DriveFiles {
    /** Bytes [from] to [to] (inclusive) of a Drive file, for the OpenSubtitles hash. */
    suspend fun range(token: String, id: String, from: Long, to: Long): ByteArray = withContext(Dispatchers.IO) {
        val url = "https://www.googleapis.com/drive/v3/files".toHttpUrl().newBuilder()
            .addPathSegment(id).addQueryParameter("alt", "media").addQueryParameter("supportsAllDrives", "true").build()
        val req = Request.Builder().url(url).header("Authorization", "Bearer $token").header("Range", "bytes=$from-$to").build()
        Http.client.newCall(req).execute().use { r ->
            if (r.code != 206) throw IOException("Google Drive returned ${r.code}")
            r.body?.bytes() ?: throw IOException("Empty response")
        }
    }

    /** A small Drive file (a subtitle) in full. Refuses anything over [max] bytes. */
    suspend fun bytes(token: String, id: String, max: Long = SubCache.MAX_BYTES): ByteArray = withContext(Dispatchers.IO) {
        val url = "https://www.googleapis.com/drive/v3/files".toHttpUrl().newBuilder()
            .addPathSegment(id).addQueryParameter("alt", "media").addQueryParameter("supportsAllDrives", "true").build()
        val req = Request.Builder().url(url).header("Authorization", "Bearer $token").build()
        Http.client.newCall(req).execute().use { r ->
            if (!r.isSuccessful) throw IOException("Google Drive returned ${r.code}")
            val len = r.header("Content-Length")?.toLongOrNull() ?: -1
            if (len > max) throw IOException("Subtitle file is too big")
            val b = r.body?.bytes() ?: throw IOException("Empty response")
            if (b.size > max) throw IOException("Subtitle file is too big")
            b
        }
    }
}
