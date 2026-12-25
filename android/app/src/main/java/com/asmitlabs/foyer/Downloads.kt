package com.asmitlabs.foyer

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.StatFs
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException

/** One saved (or saving) video. [owner] is the Google account that downloaded it. */
data class Dl(
    val id: String,
    val name: String,
    val size: Long,
    val owner: String,
    val status: DlStatus,
    val bytes: Long = 0,
    val error: String = "",
    val watched: Boolean = false,
    val added: Long = System.currentTimeMillis(),
    /** The Drive folder it came from, so the next episode can be found offline. */
    val folder: String = "",
) {
    fun toJson(): JSONObject = JSONObject()
        .put("id", id).put("name", name).put("size", size).put("owner", owner).put("status", status.name)
        .put("bytes", bytes).put("error", error).put("watched", watched).put("added", added).put("folder", folder)

    companion object {
        fun fromJson(o: JSONObject): Dl? = runCatching {
            Dl(
                id = o.getString("id"),
                name = o.optString("name"),
                size = o.optLong("size", -1),
                owner = o.optString("owner"),
                status = runCatching { DlStatus.valueOf(o.optString("status")) }.getOrDefault(DlStatus.Paused),
                bytes = o.optLong("bytes", 0),
                error = o.optString("error"),
                watched = o.optBoolean("watched", false),
                added = o.optLong("added", 0),
                folder = o.optString("folder"),
            )
        }.getOrNull()
    }
}

/** What a download would cost in space, shown before anything starts. */
data class DlPlan(
    val items: List<Item>,
    val skipped: Int,
    val bytes: Long,
    val unknownSize: Int,
    val free: Long,
    val room: Long,
) {
    val fits: Boolean get() = items.isNotEmpty() && bytes <= room

    /** For a folder that doesn't fit: the first videos, in folder order, that do. */
    fun firstThatFit(): List<Item> {
        var left = room
        val out = ArrayList<Item>()
        for (it in items) {
            val need = maxOf(it.size, 0L)
            if (need > left) break
            left -= need
            out += it
        }
        return out
    }
}

/**
 * The download list. The list itself is kept in the app's private storage (downloads.json)
 * and the videos in the app's own folder, so uninstalling Foyer removes them.
 */
object Downloads {
    private val main = Handler(Looper.getMainLooper())
    private val lock = Any()
    private val entries = ArrayList<Dl>()
    private lateinit var app: Context
    private var lastSave = 0L

    /** A copy for the UI, updated on the main thread. */
    var list by mutableStateOf<List<Dl>>(emptyList())
        private set

    fun init(ctx: Context) {
        synchronized(lock) {
            if (this::app.isInitialized) return
            app = ctx.applicationContext
            val f = File(app.filesDir, "downloads.json")
            val arr = runCatching { JSONArray(f.readText()) }.getOrNull() ?: JSONArray()
            for (i in 0 until arr.length()) {
                val d = Dl.fromJson(arr.getJSONObject(i)) ?: continue
                // A download that was running when the app died goes back in the queue.
                entries += if (d.status == DlStatus.Running) d.copy(status = DlStatus.Queued) else d
            }
        }
        publish()
    }

    // ---- Where files live ----

    /** The app's own Movies folder on shared storage, or private storage when that isn't mounted. */
    fun dir(): File {
        val ext = app.getExternalFilesDir(Environment.DIRECTORY_MOVIES)
        val d = if (ext != null && Environment.getExternalStorageState(ext) == Environment.MEDIA_MOUNTED) ext else File(app.filesDir, "downloads")
        d.mkdirs()
        return d
    }

    private fun candidates(d: Dl): List<File> {
        val name = localFileName(d.id, d.name)
        val ext = app.getExternalFilesDir(Environment.DIRECTORY_MOVIES)
        return listOfNotNull(ext?.let { File(it, name) }, File(File(app.filesDir, "downloads"), name))
    }

    fun finalFile(d: Dl): File = candidates(d).firstOrNull { it.exists() } ?: File(dir(), localFileName(d.id, d.name))
    fun partFile(d: Dl): File = File(dir(), localFileName(d.id, d.name) + ".part")

    private fun removeFiles(d: Dl) {
        for (f in candidates(d)) {
            f.delete()
            File(f.path + ".part").delete()
        }
    }

    /** Free and total bytes on the disk that holds the downloads. */
    fun disk(): Pair<Long, Long> = runCatching {
        val s = StatFs(dir().path)
        s.availableBytes to s.totalBytes
    }.getOrDefault(0L to 0L)

    // ---- Reading ----

    fun get(id: String): Dl? = synchronized(lock) { entries.firstOrNull { it.id == id } }

    /** Downloads of the signed-in account. Another account on the same phone never sees them. */
    fun mine(): List<Dl> = list.filter { it.owner == Auth.email }

    /** The saved file for [id], when it is complete and still on disk. */
    fun localFile(id: String): File? {
        val d = get(id) ?: return null
        if (d.status != DlStatus.Done || d.owner != Auth.email) return null
        val f = finalFile(d)
        return if (f.exists() && (d.size <= 0 || f.length() == d.size)) f else null
    }

    /** Whether a finished download's file has gone (deleted by a cleaner app, storage unmounted). */
    fun missing(d: Dl): Boolean = d.status == DlStatus.Done && !finalFile(d).exists()

    /** Bytes on disk for the signed-in account's downloads, finished and partial. */
    fun usedBytes(): Long = mine().sumOf { d ->
        if (d.status == DlStatus.Done) finalFile(d).takeIf { it.exists() }?.length() ?: 0L else partFile(d).length()
    }

    /** Bytes the queue still has to fetch (all accounts: it is the same disk). */
    private fun stillNeeded(): Long = synchronized(lock) {
        entries.filter { it.status != DlStatus.Done && it.status != DlStatus.Failed && it.size > 0 }.sumOf { it.size - it.bytes }
    }

    /** What downloading [items] would take, before asking the user. Already saved or queued files are skipped. */
    fun plan(items: List<Item>): DlPlan {
        val videos = items.filter { it.isVideo && !it.isDir }
        val fresh = videos.filter { v -> get(v.id).let { it == null || it.status == DlStatus.Failed } }
        val (free, total) = disk()
        return DlPlan(
            items = fresh,
            skipped = videos.size - fresh.size,
            bytes = fresh.filter { it.size > 0 }.sumOf { it.size },
            unknownSize = fresh.count { it.size <= 0 },
            free = free,
            room = roomForDownloads(free, total, stillNeeded()),
        )
    }

    // ---- Changing ----

    fun enqueue(ctx: Context, items: List<Item>, folder: String = "") {
        synchronized(lock) {
            for (it in items) {
                val old = entries.indexOfFirst { e -> e.id == it.id }
                val d = Dl(it.id, it.name, it.size, Auth.email, DlStatus.Queued, folder = folder)
                if (old >= 0) {
                    if (entries[old].status != DlStatus.Failed) continue
                    entries[old] = d.copy(bytes = entries[old].bytes)
                } else {
                    entries += d
                }
            }
        }
        changed(save = true)
        DownloadService.start(ctx)
    }

    fun pause(id: String) = update(id) { if (it.status == DlStatus.Done) it else it.copy(status = DlStatus.Paused) }

    fun resume(ctx: Context, id: String) {
        update(id) { if (it.status == DlStatus.Done) it else it.copy(status = DlStatus.Queued, error = "") }
        DownloadService.start(ctx)
    }

    /** Cancels a download in progress, or deletes a saved one. */
    fun delete(id: String) {
        val d = synchronized(lock) {
            val i = entries.indexOfFirst { it.id == id }
            if (i < 0) return
            entries.removeAt(i)
        }
        removeFiles(d)
        changed(save = true)
    }

    fun deleteWatched() = mine().filter { it.watched && it.status == DlStatus.Done }.forEach { delete(it.id) }

    fun deleteAllOf(owner: String) = synchronized(lock) { entries.filter { it.owner == owner }.map { it.id } }.forEach { delete(it) }

    fun pauseAllOf(owner: String) {
        synchronized(lock) {
            for (i in entries.indices) {
                val e = entries[i]
                if (e.owner == owner && e.status != DlStatus.Done && e.status != DlStatus.Failed) entries[i] = e.copy(status = DlStatus.Paused)
            }
        }
        changed(save = true)
    }

    fun markWatched(id: String) = update(id) { it.copy(watched = true) }

    /** Called when the app opens: carries on with anything left in the queue. */
    fun resumeQueue(ctx: Context) {
        if (synchronized(lock) { entries.any { it.status.pending } }) DownloadService.start(ctx)
    }

    // ---- Used by the service ----

    internal fun next(): Dl? = synchronized(lock) { entries.firstOrNull { it.status.pending } }

    internal fun update(id: String, save: Boolean = true, f: (Dl) -> Dl) {
        synchronized(lock) {
            val i = entries.indexOfFirst { it.id == id }
            if (i < 0) return
            entries[i] = f(entries[i])
        }
        changed(save)
    }

    internal fun requeueRunning() {
        synchronized(lock) {
            for (i in entries.indices) if (entries[i].status == DlStatus.Running) entries[i] = entries[i].copy(status = DlStatus.Queued)
        }
        changed(save = true)
    }

    internal fun setWaiting(status: DlStatus) {
        synchronized(lock) {
            for (i in entries.indices) if (entries[i].status.pending) entries[i] = entries[i].copy(status = status)
        }
        changed(save = true)
    }

    private fun changed(save: Boolean) {
        val now = System.currentTimeMillis()
        if (save || now - lastSave > 5000) {
            lastSave = now
            val text = synchronized(lock) { JSONArray().also { a -> entries.forEach { a.put(it.toJson()) } }.toString() }
            runCatching {
                val tmp = File(app.filesDir, "downloads.json.tmp")
                tmp.writeText(text)
                tmp.renameTo(File(app.filesDir, "downloads.json"))
            }
        }
        publish()
    }

    private fun publish() {
        val copy = synchronized(lock) { entries.toList() }
        main.post { list = copy }
    }
}

/**
 * Downloads the queue one file at a time, with a progress notification.
 * Partial files are kept, so a download carries on from the same byte after a network drop or a restart.
 */
class DownloadService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private var job: Job? = null
    private var callback: ConnectivityManager.NetworkCallback? = null
    private val prefs by lazy { getSharedPreferences("foyer", Context.MODE_PRIVATE) }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        Auth.init(this)
        Downloads.init(this)
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
        )
        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) { wake.trySend(Unit) }
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) { wake.trySend(Unit) }
        }
        runCatching { getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(cb) }.onSuccess { callback = cb }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val ok = runCatching {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, notification("Preparing downloads", -1), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        }.isSuccess
        if (!ok) {
            stopSelf()
            return START_NOT_STICKY
        }
        wake.trySend(Unit)
        if (job?.isActive != true) job = scope.launch { runQueue() }
        return START_NOT_STICKY
    }

    /** Android 15 limits this kind of service to 6 hours a day. Stop cleanly; the queue carries on next time. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        job?.cancel()
        Downloads.setWaiting(DlStatus.Queued)
        stopSelf()
    }

    override fun onDestroy() {
        callback?.let { runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it) } }
        scope.cancel()
        // Anything cut off here goes back to the queue rather than looking like it is still running.
        Downloads.requeueRunning()
        super.onDestroy()
    }

    private suspend fun runQueue() {
        while (scope.isActive) {
            val d = Downloads.next() ?: break
            val net = network()
            if (net != Net.Ok) {
                Downloads.setWaiting(if (net == Net.Metered) DlStatus.WaitingWifi else DlStatus.WaitingNetwork)
                notify(if (net == Net.Metered) "Waiting for Wi-Fi" else "Waiting for network", -1)
                withTimeoutOrNull(60_000) { wake.receive() }
                continue
            }
            fetch(d)
        }
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    private enum class Net { Ok, Metered, None }

    private fun network(): Net {
        val cm = getSystemService(ConnectivityManager::class.java) ?: return Net.None
        val caps = cm.activeNetwork?.let { cm.getNetworkCapabilities(it) } ?: return Net.None
        if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return Net.None
        val wifiOnly = prefs.getBoolean(PREF_DL_WIFI_ONLY, true)
        return if (wifiOnly && !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)) Net.Metered else Net.Ok
    }

    /** Downloads one file, resuming its partial copy. Returns when it is done, failed, paused or removed. */
    private suspend fun fetch(start: Dl) {
        val id = start.id
        var expected = start.size
        val part = Downloads.partFile(start)
        var offset = if (part.exists()) part.length() else 0L
        if (expected > 0 && offset > expected) {
            part.delete()
            offset = 0
        }
        Downloads.update(id) { it.copy(status = DlStatus.Running, bytes = offset, error = "") }
        var triedNewToken = false
        var backoff = 2_000L
        var stalls = 0

        while (scope.isActive) {
            if (Downloads.get(id)?.status != DlStatus.Running) return
            if (network() != Net.Ok) return // runQueue marks it waiting
            val token = try {
                Auth.token()
            } catch (e: Exception) {
                if (!Auth.signedIn) {
                    fail(id, "Sign in to Foyer again, then retry")
                    return
                }
                // Usually a network problem while refreshing the sign-in: try again shortly.
                if (++stalls >= MAX_STALLS) {
                    fail(id, e.message ?: "Could not refresh the Google sign-in")
                    return
                }
                delay(backoff)
                backoff = minOf(backoff * 2, 60_000)
                continue
            }
            val url = "https://www.googleapis.com/drive/v3/files".toHttpUrl().newBuilder()
                .addPathSegment(id).addQueryParameter("alt", "media").addQueryParameter("supportsAllDrives", "true").build()
            val req = Request.Builder().url(url).header("Authorization", "Bearer $token")
                .apply { if (offset > 0) header("Range", "bytes=$offset-") }
                .build()
            val result = try {
                Http.client.newCall(req).execute().use { r -> receive(id, r, part, offset, expected) }
            } catch (e: IOException) {
                if (isDiskFull(e)) Step.DiskFull else Step.Retry
            }
            when (result) {
                Step.Complete -> {
                    val d = Downloads.get(id) ?: return
                    finish(id, part, d)
                    // Bring the subtitle files from the same Drive folder along, so they work offline too.
                    if (d.folder.isNotEmpty()) runCatching {
                        SubCache.fetchSidecars(this, Item(d.id, d.name, "video/*", d.size, ""), Drive.children(Auth.token(), d.folder))
                    }
                    return
                }
                is Step.Restart -> {
                    part.delete()
                    offset = 0
                    if (result.newSize > 0) {
                        expected = result.newSize
                        Downloads.update(id) { it.copy(size = expected, bytes = 0) }
                    }
                }
                Step.Retry -> {
                    // Network blip or the server cut us off: carry on from what is on disk.
                    val now = part.length()
                    if (now > offset) {
                        stalls = 0
                        backoff = 2_000L
                    } else if (++stalls >= MAX_STALLS) {
                        fail(id, "Could not reach Google Drive. Retry later")
                        return
                    }
                    offset = now
                    Downloads.update(id) { it.copy(bytes = offset) }
                    delay(backoff)
                    backoff = minOf(backoff * 2, 60_000)
                }
                Step.Unauthorized -> {
                    if (triedNewToken) {
                        fail(id, "Google Drive refused the download. Sign in again, then retry")
                        return
                    }
                    triedNewToken = true
                    Auth.invalidate()
                }
                Step.DiskFull -> {
                    Downloads.update(id) { it.copy(status = DlStatus.StorageFull, bytes = part.length(), error = "Free up space on the phone, then resume") }
                    return
                }
                is Step.Failed -> {
                    fail(id, result.message)
                    return
                }
                Step.Stopped -> return
            }
        }
    }

    private sealed class Step {
        object Complete : Step()
        class Restart(val newSize: Long) : Step()
        object Retry : Step()
        object Unauthorized : Step()
        object DiskFull : Step()
        object Stopped : Step()
        class Failed(val message: String) : Step()
    }

    private fun receive(id: String, r: okhttp3.Response, part: File, offset: Long, expected: Long): Step {
        when (r.code) {
            200 -> {
                val length = r.header("Content-Length")?.toLongOrNull() ?: -1
                // The server ignored our Range header: start over rather than append a second copy.
                if (offset > 0) return Step.Restart(length)
                // The file changed size on Drive since it was queued: note the new size and fetch that.
                if (expected > 0 && length > 0 && length != expected) return Step.Restart(length)
            }
            206 -> {
                val (from, total) = parseContentRange(r.header("Content-Range"))
                if (from != offset) return Step.Restart(total ?: -1)
                // The file changed on Drive since the partial copy began: don't stitch two versions together.
                if (expected > 0 && total != null && total != expected) return Step.Restart(total)
            }
            401 -> return Step.Unauthorized
            416 -> return if (expected > 0 && offset == expected) Step.Complete else Step.Restart(-1)
            in 500..599, 429 -> return Step.Retry
            else -> return Step.Failed(driveMessage(r))
        }
        val body = r.body ?: return Step.Retry
        val total = if (r.code == 206) parseContentRange(r.header("Content-Range")).second ?: expected
        else r.header("Content-Length")?.toLongOrNull() ?: expected
        var done = offset
        var lastUi = 0L
        var sinceCheck = 0L
        val buf = ByteArray(256 * 1024)
        FileOutputStream(part, offset > 0).use { out ->
            body.byteStream().use { input ->
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    done += n
                    sinceCheck += n
                    if (sinceCheck >= CHECK_EVERY) {
                        sinceCheck = 0
                        val (free, disk) = Downloads.disk()
                        if (free < storageReserve(disk)) return Step.DiskFull
                    }
                    val now = System.currentTimeMillis()
                    if (now - lastUi > 1000) {
                        lastUi = now
                        val cur = Downloads.get(id)
                        if (cur == null || cur.status != DlStatus.Running) return Step.Stopped
                        if (network() != Net.Ok) return Step.Retry
                        Downloads.update(id, save = false) { it.copy(bytes = done) }
                        notify(cur.name, progressPercent(done, total))
                    }
                }
            }
        }
        if (Downloads.get(id)?.status != DlStatus.Running) return Step.Stopped
        return when {
            total > 0 && done == total -> Step.Complete
            total > 0 && done < total -> Step.Retry
            total > 0 -> Step.Failed("Download incomplete")
            else -> Step.Complete // size unknown and the server ended the body normally
        }
    }

    private fun finish(id: String, part: File, d: Dl) {
        if (d.size > 0 && part.length() != d.size) {
            fail(id, "Download incomplete")
            return
        }
        val target = File(Downloads.dir(), localFileName(d.id, d.name))
        if (!part.renameTo(target)) {
            fail(id, "Could not save the file")
            return
        }
        // Removed while finishing: don't leave a file nobody can see.
        if (Downloads.get(id) == null) {
            target.delete()
            return
        }
        Downloads.update(id) { it.copy(status = DlStatus.Done, bytes = target.length(), size = if (it.size > 0) it.size else target.length(), error = "") }
    }

    private fun fail(id: String, message: String) {
        Downloads.update(id) { it.copy(status = DlStatus.Failed, error = message) }
    }

    private fun driveMessage(r: okhttp3.Response): String {
        val body = runCatching { r.body?.string() }.getOrNull().orEmpty()
        val msg = runCatching { JSONObject(body).getJSONObject("error").getString("message") }.getOrNull()
        return when {
            msg != null -> "Google Drive said: $msg"
            r.code == 404 -> "This file is no longer in your Drive"
            r.code == 403 -> "Google Drive refused the download (${r.code})"
            else -> "Google Drive returned ${r.code}"
        }
    }

    private fun isDiskFull(e: IOException): Boolean {
        val m = (e.message.orEmpty() + " " + e.cause?.message.orEmpty())
        return "ENOSPC" in m || "No space left" in m
    }

    private fun notification(text: String, percent: Int): Notification {
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle("Foyer is downloading")
            .setContentText(text)
            .setContentIntent(open)
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .apply { if (percent >= 0) setProgress(100, percent, false) }
            .build()
    }

    private fun notify(text: String, percent: Int) {
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(text, percent))
    }

    companion object {
        private const val CHANNEL = "downloads"
        private const val NOTIFICATION_ID = 3
        private const val CHECK_EVERY = 64L * 1024 * 1024
        private const val MAX_STALLS = 8

        /** Call while Foyer is on screen: Android won't let a hidden app start this. */
        fun start(ctx: Context) {
            runCatching { ContextCompat.startForegroundService(ctx, Intent(ctx, DownloadService::class.java)) }
        }
    }
}
