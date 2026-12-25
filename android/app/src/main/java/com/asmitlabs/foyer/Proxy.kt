package com.asmitlabs.foyer

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.net.Uri
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import fi.iki.elonen.NanoHTTPD
import kotlinx.coroutines.runBlocking
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import java.security.SecureRandom

/**
 * A tiny web server that only listens on this phone (127.0.0.1). The video player talks to it,
 * and it forwards each request to Google Drive with the signed-in user's access token.
 * Nothing leaves the phone except the request to Google.
 */
class ProxyServer : NanoHTTPD("127.0.0.1", 0) {
    private val random = SecureRandom()

    // One unguessable token per played video, each mapped to exactly one Drive file id.
    // The file id is never taken from the request, so a token opens that one file only.
    private val grants = java.util.concurrent.ConcurrentHashMap<String, String>()

    fun url(id: String, name: String): String {
        require(Regex("^[A-Za-z0-9_-]+$").matches(id)) { "Unexpected file id" }
        val token = ByteArray(16).also { random.nextBytes(it) }.joinToString("") { "%02x".format(it) }
        grants[token] = id
        return "http://127.0.0.1:$listeningPort/s/$token/${Uri.encode(name)}"
    }

    override fun serve(session: IHTTPSession): Response {
        val host = session.headers["host"].orEmpty()
        if (!(host.startsWith("127.0.0.1") || host.startsWith("localhost"))) return plain(Response.Status.FORBIDDEN, "Forbidden")
        val parts = session.uri.split("/").filter { it.isNotEmpty() }
        if (parts.size < 2 || parts[0] != "s") return plain(Response.Status.NOT_FOUND, "Not found")
        val id = grants[parts[1]] ?: return plain(Response.Status.NOT_FOUND, "Not found")
        val name = parts.getOrNull(2).orEmpty()
        val head = session.method == Method.HEAD

        val token = try {
            runBlocking { Auth.token() }
        } catch (e: Exception) {
            return plain(Response.Status.UNAUTHORIZED, "Sign in again in Foyer")
        }
        val range = if (head) "bytes=0-0" else session.headers["range"]
        val target = "https://www.googleapis.com/drive/v3/files".toHttpUrl().newBuilder()
            .addPathSegment(id)
            .addQueryParameter("alt", "media")
            .addQueryParameter("supportsAllDrives", "true")
            .build()
        val req = Request.Builder()
            .url(target)
            .header("Authorization", "Bearer $token")
            .apply { if (range != null) header("Range", range) }
            .build()
        val upstream = try {
            Http.client.newCall(req).execute()
        } catch (e: Exception) {
            return plain(Response.Status.INTERNAL_ERROR, "Could not reach Google Drive")
        }
        val code = upstream.code
        if (code != 200 && code != 206) {
            upstream.close()
            return plain(if (code == 404) Response.Status.NOT_FOUND else if (code == 416) Response.Status.RANGE_NOT_SATISFIABLE else Response.Status.INTERNAL_ERROR, "Drive returned $code")
        }
        val mime = upstream.header("Content-Type")?.takeIf { it.startsWith("video/") } ?: mimeFor(name)
        val len = upstream.header("Content-Length")?.toLongOrNull() ?: -1L

        if (head) {
            val total = upstream.header("Content-Range")?.substringAfter('/')?.toLongOrNull() ?: len
            upstream.close()
            return newFixedLengthResponse(Response.Status.OK, mime, "").also {
                it.addHeader("Accept-Ranges", "bytes")
                it.addHeader("Content-Length", total.toString())
            }
        }
        val body = upstream.body ?: return plain(Response.Status.INTERNAL_ERROR, "Empty response")
        val status = if (code == 206) Response.Status.PARTIAL_CONTENT else Response.Status.OK
        val resp = if (len >= 0) newFixedLengthResponse(status, mime, body.byteStream(), len) else newChunkedResponse(status, mime, body.byteStream())
        resp.addHeader("Accept-Ranges", "bytes")
        upstream.header("Content-Range")?.let { resp.addHeader("Content-Range", it) }
        return resp
    }

    private fun plain(status: Response.IStatus, text: String) = newFixedLengthResponse(status, "text/plain", text)

    private fun mimeFor(name: String) = when (name.substringAfterLast('.', "").lowercase()) {
        "mkv" -> "video/x-matroska"
        "webm" -> "video/webm"
        "avi" -> "video/x-msvideo"
        "mov" -> "video/quicktime"
        "ts", "m2ts" -> "video/mp2t"
        else -> "video/mp4"
    }
}

object ProxyHost {
    private var server: ProxyServer? = null

    /**
     * [keepAlive] starts the "Foyer is streaming" service, which keeps the app alive while another app plays.
     * The built-in player leaves it off and keeps itself alive with its own media notification instead.
     */
    @Synchronized
    fun urlFor(ctx: Context, item: Item, keepAlive: Boolean = true): String {
        val s = server ?: ProxyServer().also {
            it.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false)
            server = it
        }
        if (keepAlive) keepAlive(ctx)
        return s.url(item.id, item.name)
    }

    fun keepAlive(ctx: Context) {
        ContextCompat.startForegroundService(ctx, Intent(ctx, ProxyService::class.java))
    }

    @Synchronized
    fun stop() {
        server?.stop()
        server = null
    }
}

/** Keeps the app alive while a video plays in another app, with a notification to stop it. */
class ProxyService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == "stop") {
            ProxyHost.stop()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel("stream", "Streaming", NotificationManager.IMPORTANCE_LOW))
        val stop = android.app.PendingIntent.getService(
            this, 0, Intent(this, ProxyService::class.java).setAction("stop"),
            android.app.PendingIntent.FLAG_IMMUTABLE or android.app.PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n: Notification = NotificationCompat.Builder(this, "stream")
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Foyer is streaming")
            .setContentText("Playing from your Google Drive")
            .addAction(0, "Stop", stop)
            .setOngoing(true)
            .build()
        startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        return START_NOT_STICKY
    }
}
