package com.asmitlabs.foyer

import android.app.PendingIntent
import android.app.PictureInPictureParams
import android.app.RemoteAction
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Rational
import android.view.KeyEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.focusable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import dev.jdtech.mpv.MPVLib
import dev.jdtech.mpv.MPVLib.MpvEvent
import dev.jdtech.mpv.MPVLib.MpvFormat
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Observable state shown by the player controls. Only written on the main thread. */
class PlayerState {
    var paused by mutableStateOf(true)
    var pos by mutableStateOf(0.0)
    var duration by mutableStateOf(0.0)
    var buffering by mutableStateOf(true)
    var speed by mutableStateOf(1.0)
    var tracks by mutableStateOf<List<Track>>(emptyList())
    var error by mutableStateOf("")
    var title by mutableStateOf("")
    var subScale by mutableStateOf(1.0)
    var inPip by mutableStateOf(false)
    /** Size text when the player is asking whether to delete a finished download, else empty. */
    var askDelete by mutableStateOf("")
    var hdr by mutableStateOf(HdrKind.Sdr)
    /** The next episode's name while the end-of-episode countdown runs, else empty. */
    var upNext by mutableStateOf("")
    var upNextIn by mutableStateOf(0)
    /** Size text when the countdown also offers to delete the finished download. */
    var upNextDelete by mutableStateOf("")
    // Subtitle search
    var subResults by mutableStateOf<List<SubResult>>(emptyList())
    var subNote by mutableStateOf("")
    var subBusy by mutableStateOf(false)
    /** Goes up each time a found subtitle is loaded, so the panel can close. */
    var subLoaded by mutableStateOf(0)
    /** Rows for the Info panel, filled when it opens. */
    var info by mutableStateOf<List<Pair<String, String>>>(emptyList())
}

/**
 * Full-screen player. libmpv renders straight into a SurfaceView; the controls are Compose drawn on top.
 * The video comes from the local loopback proxy, so Drive tokens never reach the player.
 */
class PlayerActivity : ComponentActivity(), MPVLib.EventObserver {
    private val main = Handler(Looper.getMainLooper())
    private val state = PlayerState()
    private var mpv: MPVLib? = null
    private var item: Item? = null
    private var url = ""
    private var surfaceAttached = false
    private var started = false
    private var destroyed = false
    private var lastSaved = 0L
    private var focusRequest: AudioFocusRequest? = null
    private var hadFocusLoss = false
    private var videoW = 0L
    private var videoH = 0L
    private var backgroundService = false
    private var hiddenVid: String? = null
    private var receiving = false

    // Downloads: a saved copy plays straight from the phone, and watching it can free the space.
    private var local: java.io.File? = null
    private var startPos = 0.0
    private var lastPos = -1.0
    private var played = 0.0
    private var reachedEnd = false
    private var asked = false
    private var deleteOnClose = false

    // Next episode: the folder's videos, loaded once in the background.
    private var folder = ""
    private var siblings: List<Item>? = null
    private var langApplied = false
    private var fileLoaded = false
    private var sidecarsLoaded = false
    private val addedSubs = HashSet<String>()
    private var subQuery: SubQuery? = null
    private var next: Item? = null
    private val countdown = object : Runnable {
        override fun run() {
            if (destroyed || state.upNext.isEmpty()) return
            if (state.upNextIn <= 1) {
                next?.let { playNext(it) }
            } else {
                state.upNextIn -= 1
                main.postDelayed(this, 1000)
            }
        }
    }

    private val prefs by lazy { getSharedPreferences("foyer", Context.MODE_PRIVATE) }
    private val pipSupported by lazy { packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE) }

    /** The PiP play/pause button, and headphones being unplugged. */
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) {
            when (i.action) {
                ACTION_PIP_TOGGLE -> togglePause()
                AudioManager.ACTION_AUDIO_BECOMING_NOISY -> live()?.setPropertyBoolean("pause", true)
            }
        }
    }

    /** What the media notification and lock screen buttons do. */
    private val controls = object : PlaybackBridge.Controls {
        override fun play() {
            live()?.setPropertyBoolean("pause", false)
            requestAudioFocus()
        }
        override fun pause() { live()?.setPropertyBoolean("pause", true) }
        override fun seekTo(seconds: Double) = this@PlayerActivity.seekTo(seconds)
        override fun close() = finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val id = intent.getStringExtra(EXTRA_ID)
        val name = intent.getStringExtra(EXTRA_NAME).orEmpty()
        if (id.isNullOrEmpty()) {
            finish()
            return
        }
        val it = Item(id, name, "video/*", intent.getLongExtra(EXTRA_SIZE, -1L), "")
        item = it
        state.title = name
        folder = intent.getStringExtra(EXTRA_FOLDER).orEmpty()
        state.subScale = cleanSubScale(prefs.getFloat(PREF_SUB_SCALE, 1f))
        Auth.init(this)
        Downloads.init(this)
        local = Downloads.localFile(id)

        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (Build.VERSION.SDK_INT >= 28) {
            window.attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        }
        hdrDisplay = detectDisplayHdr()
        if (Build.VERSION.SDK_INT >= 26 && hdrDisplay.any) {
            window.colorMode = ActivityInfo.COLOR_MODE_HDR
        }
        hideBars()

        try {
            url = local?.absolutePath ?: ProxyHost.urlFor(this, it, keepAlive = false)
            val m = MPVLib.create(this) ?: throw IllegalStateException("libmpv did not start")
            mpv = m
            configure(m)
            m.init()
            m.addObserver(this)
            m.observeProperty("time-pos", MpvFormat.MPV_FORMAT_DOUBLE)
            m.observeProperty("duration", MpvFormat.MPV_FORMAT_DOUBLE)
            m.observeProperty("pause", MpvFormat.MPV_FORMAT_FLAG)
            m.observeProperty("paused-for-cache", MpvFormat.MPV_FORMAT_FLAG)
            m.observeProperty("speed", MpvFormat.MPV_FORMAT_DOUBLE)
            m.observeProperty("track-list/count", MpvFormat.MPV_FORMAT_INT64)
            m.observeProperty("aid", MpvFormat.MPV_FORMAT_STRING)
            m.observeProperty("sid", MpvFormat.MPV_FORMAT_STRING)
            m.observeProperty("video-params/dw", MpvFormat.MPV_FORMAT_INT64)
            m.observeProperty("video-params/dh", MpvFormat.MPV_FORMAT_INT64)
            m.observeProperty("eof-reached", MpvFormat.MPV_FORMAT_FLAG)
        } catch (e: Throwable) {
            fallBack(it, e.message)
            return
        }

        // Only one built-in player at a time: picking a new video while one sits in PiP closes the old one.
        PlaybackBridge.controls?.close()
        PlaybackBridge.state = state
        PlaybackBridge.controls = controls

        val filter = IntentFilter(ACTION_PIP_TOGGLE).apply { addAction(AudioManager.ACTION_AUDIO_BECOMING_NOISY) }
        ContextCompat.registerReceiver(this, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        receiving = true

        addOnPictureInPictureModeChangedListener { info ->
            state.inPip = info.isInPictureInPictureMode
            // Leaving PiP while stopped means the user swiped the PiP window away: close the player.
            if (!info.isInPictureInPictureMode && lifecycle.currentState == Lifecycle.State.CREATED) finish()
        }
        updatePip()
        loadSiblings()

        setContent {
            FoyerTheme {
                PlayerScreen(
                    state = state,
                    surfaceCallback = surfaceCallback,
                    onTogglePause = { togglePause() },
                    onSeekBy = { seekBy(it) },
                    onSeekTo = { seekTo(it) },
                    onPickAudio = { setAudio(it) },
                    onPickSub = { setSub(it) },
                    onSpeed = { setSpeed(it) },
                    onSubScale = { setSubScale(it) },
                    canPip = pipEnabled(),
                    onPip = { enterPip() },
                    onAnswerDelete = { delete -> answerDelete(delete) },
                    onInfo = { state.info = mediaInfo() },
                    onUpNext = { choice -> answerUpNext(choice) },
                    onFindSubs = { findSubs() },
                    onPickFound = { r -> pickFoundSub(r) },
                    onExternal = { openExternalAndFinish() },
                    onClose = { finish() },
                    activity = this,
                )
            }
        }
    }

    private fun configure(m: MPVLib) {
        // Our own stream URLs carry a one-off local token, so keep mpv's logs quiet.
        m.requestLogMessages("warn")
        for ((k, v) in baseHdrOptions(hdrDisplay)) m.setOptionString(k, v)
        m.setOptionString("gpu-context", "android")
        m.setOptionString("opengl-es", "yes")
        m.setOptionString("hwdec", "mediacodec,mediacodec-copy")
        m.setOptionString("hwdec-codecs", "h264,hevc,mpeg4,mpeg2video,vp8,vp9,av1")
        m.setOptionString("ao", "audiotrack,opensles")
        m.setOptionString("audio-set-media-role", "yes")
        m.setOptionString("keep-open", "yes")
        m.setOptionString("force-window", "no")
        m.setOptionString("save-position-on-quit", "no")
        m.setOptionString("osd-level", "0")
        m.setOptionString("input-default-bindings", "no")
        m.setOptionString("sub-auto", "no")
        m.setOptionString("sub-scale", state.subScale.toString())
        m.setOptionString("cache", "yes")
        m.setOptionString("demuxer-max-bytes", "64MiB")
        m.setOptionString("demuxer-max-back-bytes", "32MiB")
        m.setOptionString("demuxer-readahead-secs", "60")
        m.setOptionString("network-timeout", "30")
        m.setOptionString("tls-verify", "yes")
    }

    // ---- Surface: mpv draws into the SurfaceView's Surface ----

    private val surfaceCallback = object : SurfaceHolder.Callback {
        override fun surfaceCreated(holder: SurfaceHolder) {
            val m = live() ?: return
            m.attachSurface(holder.surface)
            surfaceAttached = true
            m.setOptionString("force-window", "yes")
            m.setPropertyString("vo", if (hdrDisplay.any) "gpu-next" else "gpu")
            if (!started) {
                started = true
                startPlayback(m)
            }
        }

        override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
            live()?.setPropertyString("android-surface-size", "${width}x$height")
        }

        override fun surfaceDestroyed(holder: SurfaceHolder) {
            val m = live() ?: return
            surfaceAttached = false
            m.setPropertyString("vo", "null")
            m.setOptionString("force-window", "no")
            m.detachSurface()
        }
    }

    private fun live(): MPVLib? = if (destroyed) null else mpv

    private fun startPlayback(m: MPVLib) {
        requestAudioFocus()
        langApplied = false
        fileLoaded = false
        sidecarsLoaded = false
        addedSubs.clear()
        if (!backgroundService && prefs.getBoolean(PREF_BACKGROUND, true)) backgroundService = PlaybackService.start(this)
        val saved = prefs.getLong(resumeKey(item!!.id), 0L).toDouble()
        val start = resumeStart(saved, 0.0)
        startPos = start ?: 0.0
        lastPos = startPos
        val cmd = if (start != null) {
            arrayOf("loadfile", url, "replace", "-1", "start=${start.toLong()}")
        } else {
            arrayOf("loadfile", url, "replace")
        }
        m.command(cmd)
        m.setPropertyBoolean("pause", false)
    }

    // ---- Commands from the controls ----

    private fun togglePause() {
        val m = live() ?: return
        val now = m.getPropertyBoolean("pause") ?: state.paused
        m.setPropertyBoolean("pause", !now)
        if (now) requestAudioFocus()
    }

    private fun seekBy(delta: Double) {
        val m = live() ?: return
        m.command(arrayOf("seek", delta.toString(), "relative"))
    }

    private fun seekTo(pos: Double) {
        val m = live() ?: return
        m.command(arrayOf("seek", pos.toString(), "absolute"))
    }

    private fun setAudio(id: Int) {
        live()?.setPropertyString("aid", id.toString())
        rememberLanguage("audio", state.tracks.firstOrNull { it.kind == TrackKind.Audio && it.id == id }?.lang)
    }

    /** id 0 turns subtitles off. */
    private fun setSub(id: Int) {
        live()?.setPropertyString("sid", if (id == 0) "no" else id.toString())
        rememberLanguage("sub", if (id == 0) "off" else state.tracks.firstOrNull { it.kind == TrackKind.Sub && it.id == id }?.lang)
    }

    // ---- Audio and subtitle languages, remembered per folder (a show's season) ----

    private fun rememberLanguage(kind: String, lang: String?) {
        if (folder.isEmpty() || lang.isNullOrBlank()) return
        val j = runCatching { JSONObject(prefs.getString(langKey(folder), null) ?: "{}") }.getOrDefault(JSONObject())
        j.put(kind, lang)
        prefs.edit().putString(langKey(folder), j.toString()).apply()
    }

    /** On each new file: pick the audio and subtitle languages chosen earlier in this folder, when the file has them. */
    private fun applyLanguages() {
        // Wait until mpv has listed the file's tracks.
        if (langApplied || folder.isEmpty() || state.tracks.isEmpty()) return
        langApplied = true
        val m = live() ?: return
        val j = prefs.getString(langKey(folder), null)?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return
        val tracks = state.tracks
        pickTrack(tracks, TrackKind.Audio, j.optString("audio"))?.let { id ->
            if (tracks.none { it.kind == TrackKind.Audio && it.id == id && it.selected }) m.setPropertyString("aid", id.toString())
        }
        when (val sub = j.optString("sub")) {
            "" -> {}
            "off" -> m.setPropertyString("sid", "no")
            else -> pickTrack(tracks, TrackKind.Sub, sub)?.let { id -> m.setPropertyString("sid", id.toString()) }
        }
    }

    private fun setSpeed(s: Double) {
        live()?.setPropertyDouble("speed", s)
    }

    private fun setSubScale(s: Double) {
        state.subScale = s
        live()?.setPropertyDouble("sub-scale", s)
        prefs.edit().putFloat(PREF_SUB_SCALE, s.toFloat()).apply()
    }

    // ---- Downloads: after watching ----

    private fun watchedThisSession() = watchedEnough(played, startPos, state.pos, state.duration, reachedEnd)

    /** At the end of a downloaded video: remember it was watched, and ask about deleting it if the user wants that. */
    private fun finishedDownload() {
        val f = local ?: return
        val id = item?.id ?: return
        if (!watchedThisSession()) return
        Downloads.markWatched(id)
        if (!asked && AfterWatch.of(prefs.getString(PREF_DL_AFTER, null)) == AfterWatch.Ask) {
            asked = true
            state.askDelete = humanBytes(f.length())
        }
    }

    private fun answerDelete(delete: Boolean) {
        state.askDelete = ""
        if (delete) {
            deleteOnClose = true
            finish()
        }
    }

    // ---- Next episode ----

    /** The folder's videos: from Drive when online, otherwise the downloads saved from that folder. */
    private fun loadSiblings() {
        if (folder.isEmpty() || folder == "home") return
        lifecycleScope.launch {
            siblings = try {
                Drive.children(Auth.token(), folder)
            } catch (e: Exception) {
                Downloads.mine().filter { it.folder == folder && it.status == DlStatus.Done && Downloads.localFile(it.id) != null }
                    .map { Item(it.id, it.name, "video/*", it.size, "") }
            }
            loadSidecars()
        }
    }

    // ---- Subtitle files next to the video ----

    /** Adds the .srt/.ass/.ssa/.vtt files that sit beside this video in Drive (saved on the phone, so offline too). */
    private fun loadSidecars() {
        val cur = item ?: return
        if (sidecarsLoaded || !fileLoaded) return
        // Online, wait for the folder listing; offline (or no folder) the saved copies are all there is.
        if (folder.isNotEmpty() && folder != "home" && siblings == null) return
        sidecarsLoaded = true
        lifecycleScope.launch {
            siblings?.let { runCatching { SubCache.fetchSidecars(this@PlayerActivity, cur, it) } }
            if (item?.id == cur.id) addSubFiles(cur, SubCache.files(this@PlayerActivity, cur.id))
        }
    }

    // ---- Subtitle search: OpenSubtitles first, SubDL as the fallback ----

    private suspend fun subtitleQuery(cur: Item): SubQuery {
        val g = MetaTools.guess(cur.name, true)
        val ep = episodeNumber(cur.name)
        val l = local
        val hash = if (l != null) withContext(Dispatchers.IO) { SubSearch.hashLocal(l) } else if (cur.size > 0) SubSearch.hashDrive(cur.id, cur.size) else null
        val remembered = prefs.getString(langKey(folder), null)?.let { runCatching { JSONObject(it).optString("sub") }.getOrNull() }
            ?.takeIf { it != "off" }.orEmpty()
        val phone = android.os.LocaleList.getDefault().let { list -> (0 until list.size()).map { list[it].language } }
        return SubQuery(g.title.ifEmpty { cur.name.substringBeforeLast('.') }, g.year, ep?.first, ep?.second, hash, searchLanguages(remembered, phone))
    }

    private fun findSubs(skip: Set<String> = emptySet(), note: String = "") {
        val cur = item ?: return
        state.subBusy = true
        state.subResults = emptyList()
        state.subNote = note
        lifecycleScope.launch {
            val q = subQuery?.takeIf { item?.id == cur.id && skip.isNotEmpty() } ?: subtitleQuery(cur)
            subQuery = q
            val (results, why) = SubSearch.search(this@PlayerActivity, q, skip)
            if (item?.id != cur.id) return@launch
            state.subResults = results
            state.subNote = listOf(note, why).filter { it.isNotEmpty() }.joinToString(" ")
            state.subBusy = false
        }
    }

    private fun pickFoundSub(r: SubResult) {
        val cur = item ?: return
        val q = subQuery ?: return
        state.subBusy = true
        lifecycleScope.launch {
            try {
                val provider = SubSearch.provider(this@PlayerActivity, r.provider) ?: throw java.io.IOException("${r.provider} isn't available")
                val (name, bytes) = provider.download(r, q)
                val ext = name.substringAfterLast('.', "").lowercase().takeIf { it in SUB_EXT } ?: "srt"
                val lang = twoLetter(r.lang)
                // Saved beside the video's other subtitles, named so the language reads back from the name offline.
                val saveAs = "${cur.name.substringBeforeLast('.')}.${lang.ifEmpty { "und" }}.${r.provider.lowercase()}${r.id.filter { it.isLetterOrDigit() }.take(24)}.$ext"
                val f = withContext(Dispatchers.IO) { SubCache.save(this@PlayerActivity, cur.id, saveAs, bytes) }
                if (item?.id != cur.id) return@launch
                val m = live() ?: return@launch
                addedSubs.add(f.absolutePath)
                val title = "${languageName(lang).ifEmpty { "Subtitles" }} (${r.provider})"
                m.command(if (lang.isNotEmpty()) arrayOf("sub-add", f.absolutePath, "select", title, lang) else arrayOf("sub-add", f.absolutePath, "select", title))
                refreshTracks()
                if (lang.isNotEmpty()) rememberLanguage("sub", lang)
                state.subBusy = false
                state.subLoaded += 1
            } catch (e: SubLimitReached) {
                if (r.provider != "SubDL" && SubDl.available) {
                    findSubs(skip = setOf(r.provider), note = "${e.message}. Showing SubDL instead.")
                } else {
                    state.subNote = e.message.orEmpty()
                    state.subBusy = false
                }
            } catch (e: Exception) {
                state.subNote = e.message ?: "Couldn't download that subtitle"
                state.subBusy = false
            }
        }
    }

    /** Hands saved subtitle files to mpv, then picks one if the user hasn't already chosen. */
    private fun addSubFiles(cur: Item, files: List<java.io.File>) {
        val m = live() ?: return
        val subs = sidecarsFor(cur.name, files.map { Item(it.absolutePath, it.name, "text/plain", it.length(), "") })
        var added = false
        for (s in subs) {
            if (!addedSubs.add(s.item.id)) continue
            val args = if (s.lang.isNotEmpty()) arrayOf("sub-add", s.item.id, "auto", sidecarTitle(s), s.lang) else arrayOf("sub-add", s.item.id, "auto", sidecarTitle(s))
            runCatching { m.command(args) }
            added = true
        }
        if (!added) return
        val count = m.getPropertyInt("track-list/count") ?: return
        state.tracks = parseTracks(count) { m.getPropertyString(it) }
        langApplied = false
        applyLanguages()
        // Nothing chosen yet and no "off" remembered for this show: use the phone's language, or the only file there is.
        val remembered = prefs.getString(langKey(folder), null)?.let { runCatching { JSONObject(it).optString("sub") }.getOrNull() }.orEmpty()
        if (remembered.isEmpty() && state.tracks.none { it.kind == TrackKind.Sub && it.selected }) {
            val external = state.tracks.filter { it.kind == TrackKind.Sub && it.external }
            val pick = pickTrack(external, TrackKind.Sub, java.util.Locale.getDefault().language) ?: external.singleOrNull()?.id
            pick?.let { m.setPropertyString("sid", it.toString()) }
        }
    }

    /** Only series get the countdown: a folder of films shouldn't roll into the next film. */
    private fun isEpisode(name: String) = episodeNumber(name) != null || MetaTools.guess(name, true).episode

    private fun offerNext() {
        val cur = item ?: return
        if (state.upNext.isNotEmpty() || !isEpisode(cur.name)) return
        val n = nextEpisode(cur.id, siblings ?: return) ?: return
        next = n
        state.upNext = n.name
        state.upNextIn = UP_NEXT_SECONDS
        // "Ask me" about deleting the download becomes a button on the countdown instead of a second prompt.
        state.upNextDelete = state.askDelete
        state.askDelete = ""
        main.removeCallbacks(countdown)
        main.postDelayed(countdown, 1000)
    }

    /** 0 cancels the countdown, 1 plays the next episode now, 2 deletes this download and plays the next. */
    private fun answerUpNext(choice: Int) {
        main.removeCallbacks(countdown)
        val n = next
        when (choice) {
            1 -> n?.let { playNext(it) }
            2 -> {
                deleteOnClose = true
                n?.let { playNext(it) }
            }
            else -> {
                state.upNext = ""
                state.askDelete = state.upNextDelete
                state.upNextDelete = ""
            }
        }
    }

    /** Switches to [n] in this same player, so PiP, background play and the notification carry on. */
    private fun playNext(n: Item) {
        main.removeCallbacks(countdown)
        val m = live() ?: return
        saveResume()
        runCatching { afterWatchCleanup() }
        val l = Downloads.localFile(n.id)
        val u = l?.absolutePath ?: runCatching { ProxyHost.urlFor(this, n, keepAlive = false) }.getOrNull()
        state.upNext = ""
        state.upNextDelete = ""
        state.askDelete = ""
        if (u == null) {
            state.error = "Couldn't open the next episode. Check your connection."
            return
        }
        item = n
        local = l
        url = u
        next = null
        played = 0.0
        reachedEnd = false
        asked = false
        deleteOnClose = false
        state.title = n.name
        state.tracks = emptyList()
        state.hdr = HdrKind.Sdr
        state.pos = 0.0
        state.duration = 0.0
        state.buffering = true
        state.error = ""
        startPlayback(m)
        PlaybackBridge.changed()
    }

    /** Runs after mpv has let go of the file. */
    private fun afterWatchCleanup() {
        val f = local ?: return
        val it = item ?: return
        val watched = watchedThisSession()
        if (watched) Downloads.markWatched(it.id)
        val auto = watched && AfterWatch.of(prefs.getString(PREF_DL_AFTER, null)) == AfterWatch.Delete
        if (deleteOnClose || auto) {
            val size = humanBytes(f.length())
            Downloads.delete(it.id)
            Toast.makeText(applicationContext, "Deleted the download of ${it.name}, freeing $size", Toast.LENGTH_LONG).show()
        }
    }

    // ---- Picture-in-picture ----

    private fun pipEnabled() = pipSupported && prefs.getBoolean(PREF_PIP, true)

    private fun pipParams(): PictureInPictureParams {
        val b = PictureInPictureParams.Builder()
        pipAspect(videoW, videoH)?.let { (w, h) -> b.setAspectRatio(Rational(w, h)) }
        val playing = !state.paused
        val icon = Icon.createWithResource(this, if (playing) android.R.drawable.ic_media_pause else android.R.drawable.ic_media_play)
        val label = if (playing) "Pause" else "Play"
        val pi = PendingIntent.getBroadcast(
            this, 0, Intent(ACTION_PIP_TOGGLE).setPackage(packageName),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        b.setActions(listOf(RemoteAction(icon, label, label, pi)))
        if (Build.VERSION.SDK_INT >= 31) {
            // Android 12+ moves a playing video into PiP by itself when the user goes home.
            b.setAutoEnterEnabled(pipEnabled() && playing && state.error.isEmpty())
            b.setSeamlessResizeEnabled(false)
        }
        return b.build()
    }

    private fun updatePip() {
        if (!pipSupported || destroyed) return
        runCatching { setPictureInPictureParams(pipParams()) }
    }

    private fun enterPip() {
        if (!pipEnabled() || state.error.isNotEmpty()) return
        runCatching { enterPictureInPictureMode(pipParams()) }
    }

    /** Media keys on a TV remote, headset or keyboard. D-pad keys are handled by the controls themselves. */
    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val m = live() ?: return super.onKeyDown(keyCode, event)
        when (keyCode) {
            KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, KeyEvent.KEYCODE_SPACE -> togglePause()
            KeyEvent.KEYCODE_MEDIA_PLAY -> controls.play()
            KeyEvent.KEYCODE_MEDIA_PAUSE -> m.setPropertyBoolean("pause", true)
            KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> seekBy(30.0)
            KeyEvent.KEYCODE_MEDIA_REWIND -> seekBy(-30.0)
            KeyEvent.KEYCODE_MEDIA_STOP -> finish()
            else -> return super.onKeyDown(keyCode, event)
        }
        return true
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        // Before Android 12 there is no auto-enter, so go into PiP when the user leaves with a video playing.
        if (Build.VERSION.SDK_INT < 31 && !state.paused) enterPip()
    }

    // ---- Events from mpv. These arrive on mpv's own thread, so hop to main. ----

    override fun event(eventId: Int) {
        if (eventId == MpvEvent.MPV_EVENT_FILE_LOADED) main.post {
            refreshTracks()
            applyHdr()
            applyLanguages()
            fileLoaded = true
            loadSidecars()
        }
    }

    private var hdrDisplay = DisplayHdr.NONE
    private var hdrMode = HdrMode.Sdr
    private var doviProfile: String? = null

    @Suppress("DEPRECATION")
    private fun detectDisplayHdr(): DisplayHdr {
        if (Build.VERSION.SDK_INT < 26) return DisplayHdr.NONE
        return runCatching {
            val d = if (Build.VERSION.SDK_INT >= 30) display else windowManager.defaultDisplay
            if (d == null || !d.isHdr) return DisplayHdr.NONE
            val types = if (Build.VERSION.SDK_INT >= 34) d.mode.supportedHdrTypes
            else d.hdrCapabilities?.supportedHdrTypes ?: IntArray(0)
            DisplayHdr(
                hdr10 = android.view.Display.HdrCapabilities.HDR_TYPE_HDR10 in types,
                hlg = android.view.Display.HdrCapabilities.HDR_TYPE_HLG in types,
                dolbyVision = android.view.Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION in types,
                hdr10Plus = android.view.Display.HdrCapabilities.HDR_TYPE_HDR10_PLUS in types,
            )
        }.getOrDefault(DisplayHdr.NONE)
    }

    /** Pick passthrough or SDR tone-mapping from the loaded video's colour parameters. */
    private fun applyHdr() {
        val m = live() ?: return
        val gamma = m.getPropertyString("video-params/gamma")
        val video = classifyVideo(m.getPropertyString("video-params/primaries"), gamma)
        val decision = decideHdr(hdrDisplay, video)
        for ((k, v) in decision.options) runCatching { m.setPropertyString(k, v) }
        hdrMode = decision.mode
        doviProfile = runCatching { m.getPropertyString("current-tracks/video/dolby-vision-profile") }.getOrNull()
        state.hdr = hdrKind(gamma, doviProfile)
    }

    /** What the Info panel shows: the video, the HDR decision and the tracks in use. */
    private fun mediaInfo(): List<Pair<String, String>> {
        val m = live() ?: return emptyList()
        fun p(name: String): String? = runCatching { m.getPropertyString(name) }.getOrNull()?.takeIf { it.isNotBlank() }
        val rows = ArrayList<Pair<String, String>>()
        fun add(label: String, value: String?) {
            if (!value.isNullOrBlank()) rows += label to value
        }
        add("Source", if (local != null) "Downloaded copy on this phone" else "Streaming from Google Drive")
        add("Resolution", resolutionLabel(p("video-params/w")?.toIntOrNull(), p("video-params/h")?.toIntOrNull()))
        add("Video codec", p("current-tracks/video/codec-desc") ?: p("video-codec") ?: p("current-tracks/video/codec"))
        add("Frame rate", fpsLabel(p("container-fps")?.toDoubleOrNull() ?: p("estimated-vf-fps")?.toDoubleOrNull()))
        add("Bit depth", (bitDepth(p("video-params/hw-pixelformat")) ?: bitDepth(p("video-params/pixelformat")))?.let { "$it-bit" })
        add("Dynamic range", hdrLabel(state.hdr, doviProfile))
        add("Colour", listOfNotNull(p("video-params/primaries"), p("video-params/gamma")).joinToString(" / "))
        add("Decoder", p("hwdec-current")?.takeIf { it != "no" }?.let { "Hardware ($it)" } ?: "Software")
        add("Screen", screenLabel(hdrDisplay))
        add("Output", outputLabel(hdrMode))
        add("Audio", state.tracks.firstOrNull { it.kind == TrackKind.Audio && it.selected }?.let { trackLabel(it) } ?: p("audio-codec-name"))
        add("Subtitles", state.tracks.firstOrNull { it.kind == TrackKind.Sub && it.selected }?.let { trackLabel(it) } ?: "Off")
        add("File size", humanBytes(local?.length() ?: item?.size ?: -1L))
        return rows
    }

    override fun eventEndFile(reason: Int, error: Int) {
        main.post {
            when (reason) {
                MPVLib.MpvEndFileReason.MPV_END_FILE_REASON_ERROR ->
                    state.error = "This video could not be played (mpv error $error). You can try another player app."
                MPVLib.MpvEndFileReason.MPV_END_FILE_REASON_EOF -> clearResume()
            }
        }
    }

    override fun eventProperty(property: String, value: Double) {
        main.post {
            when (property) {
                "time-pos" -> {
                    // Count only time that actually played; seeks jump further than this.
                    val step = value - lastPos
                    if (lastPos >= 0 && !state.paused && step > 0 && step < 3) played += step
                    lastPos = value
                    state.pos = value
                    state.buffering = false
                    saveResumeThrottled()
                }
                "duration" -> state.duration = value
                "speed" -> state.speed = value
            }
            if (property != "time-pos") PlaybackBridge.changed()
        }
    }

    override fun eventProperty(property: String, value: Boolean) {
        main.post {
            when (property) {
                "pause" -> {
                    state.paused = value
                    updatePip()
                    PlaybackBridge.changed()
                }
                "paused-for-cache" -> state.buffering = value
                "eof-reached" -> if (value) {
                    reachedEnd = true
                    finishedDownload()
                    offerNext()
                }
            }
        }
    }

    override fun eventProperty(property: String, value: Long) {
        when (property) {
            "track-list/count" -> main.post { refreshTracks() }
            "video-params/dw" -> main.post { if (value > 0 && value != videoW) { videoW = value; updatePip() } }
            "video-params/dh" -> main.post { if (value > 0 && value != videoH) { videoH = value; updatePip() } }
        }
    }

    override fun eventProperty(property: String, value: String) {
        if (property == "aid" || property == "sid") main.post { refreshTracks() }
    }

    private fun refreshTracks() {
        val m = live() ?: return
        val count = m.getPropertyInt("track-list/count") ?: return
        state.tracks = parseTracks(count) { m.getPropertyString(it) }
        applyLanguages()
    }

    // ---- Resume position ----

    private fun saveResumeThrottled() {
        val now = System.currentTimeMillis()
        if (now - lastSaved < 5000) return
        lastSaved = now
        saveResume()
        PlaybackBridge.changed()
    }

    private fun saveResume() {
        val it = item ?: return
        if (!started || state.duration <= 0.0) return
        val e = prefs.edit()
        if (state.pos < 10.0 || shouldClearResume(state.pos, state.duration)) {
            e.remove(resumeKey(it.id))
            Watching.remove(prefs, it.id)
        } else {
            e.putLong(resumeKey(it.id), state.pos.toLong())
            val size = local?.length() ?: it.size
            Watching.save(prefs, Resume(it.id, it.name, size, folder, Auth.email, state.pos.toLong(), state.duration.toLong(), System.currentTimeMillis()))
        }
        e.apply()
    }

    private fun clearResume() {
        item?.let {
            prefs.edit().remove(resumeKey(it.id)).apply()
            Watching.remove(prefs, it.id)
        }
    }

    // ---- Audio focus: be polite to other apps and calls ----

    private fun requestAudioFocus() {
        val am = getSystemService(AudioManager::class.java) ?: return
        if (focusRequest == null) {
            focusRequest = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build(),
                )
                .setOnAudioFocusChangeListener { change ->
                    if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
                        main.post { live()?.setPropertyBoolean("pause", true) }
                    }
                }
                .build()
        }
        am.requestAudioFocus(focusRequest!!)
    }

    // ---- Failure handling ----

    private fun fallBack(it: Item, why: String?) {
        Toast.makeText(this, "Foyer's built-in player could not start${if (why.isNullOrBlank()) "" else " ($why)"}. Opening another player app.", Toast.LENGTH_LONG).show()
        // A saved copy that won't play falls back to streaming it, which needs the internet.
        val u = if (url.isNotEmpty() && local == null) url.also { runCatching { ProxyHost.keepAlive(this) } }
        else runCatching { ProxyHost.urlFor(this, it) }.getOrDefault("")
        if (u.isEmpty() || !Handoff.open(this, u, it.name)) {
            Toast.makeText(this, "No video player app found. Install VLC, mpv or MX Player.", Toast.LENGTH_LONG).show()
        }
        destroyMpv()
        finish()
    }

    private fun openExternalAndFinish() {
        val it = item ?: return
        // Other apps can't read Foyer's saved copy, so they always stream.
        val u = if (local != null) runCatching { ProxyHost.urlFor(this, it) }.getOrDefault("") else url.also { runCatching { ProxyHost.keepAlive(this) } }
        if (u.isNotEmpty() && Handoff.open(this, u, it.name)) {
            live()?.setPropertyBoolean("pause", true)
            finish()
        } else {
            Toast.makeText(this, "No video player app found. Install VLC, mpv or MX Player.", Toast.LENGTH_LONG).show()
        }
    }

    // ---- Lifecycle ----

    private fun hideBars() {
        val c = WindowInsetsControllerCompat(window, window.decorView)
        c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        c.hide(WindowInsetsCompat.Type.systemBars())
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideBars()
    }

    override fun onStart() {
        super.onStart()
        showVideo()
    }

    override fun onStop() {
        super.onStop()
        saveResume()
        if (backgroundService && !isFinishing) {
            // Background play: keep the audio going, but stop decoding pictures nobody can see.
            hideVideo()
        } else {
            live()?.setPropertyBoolean("pause", true)
        }
    }

    private fun hideVideo() {
        val m = live() ?: return
        if (hiddenVid != null) return
        val v = m.getPropertyString("vid") ?: return
        if (v == "no") return
        hiddenVid = v
        m.setPropertyString("vid", "no")
    }

    private fun showVideo() {
        val v = hiddenVid ?: return
        hiddenVid = null
        live()?.setPropertyString("vid", v)
    }

    override fun onDestroy() {
        super.onDestroy()
        destroyMpv()
    }

    private fun destroyMpv() {
        if (destroyed) return
        destroyed = true
        main.removeCallbacksAndMessages(null)
        if (receiving) {
            runCatching { unregisterReceiver(receiver) }
            receiving = false
        }
        if (PlaybackBridge.controls === controls) {
            PlaybackBridge.controls = null
            PlaybackBridge.state = null
            if (backgroundService) PlaybackService.stop(this)
        }
        backgroundService = false
        val m = mpv ?: return
        mpv = null
        runCatching { saveResumeFinal() }
        runCatching { m.removeObserver(this) }
        runCatching { m.command(arrayOf("stop")) }
        if (surfaceAttached) runCatching { m.detachSurface() }
        runCatching { m.destroy() }
        runCatching { afterWatchCleanup() }
        focusRequest?.let { r -> getSystemService(AudioManager::class.java)?.abandonAudioFocusRequest(r) }
        focusRequest = null
    }

    private fun saveResumeFinal() = saveResume()

    companion object {
        const val EXTRA_ID = "id"
        const val EXTRA_NAME = "name"
        const val EXTRA_SIZE = "size"
        const val EXTRA_FOLDER = "folder"
        private const val UP_NEXT_SECONDS = 10
        private const val ACTION_PIP_TOGGLE = "com.asmitlabs.foyer.PIP_TOGGLE"

        fun intent(ctx: Context, item: Item, folder: String = ""): Intent =
            Intent(ctx, PlayerActivity::class.java)
                .putExtra(EXTRA_ID, item.id)
                .putExtra(EXTRA_NAME, item.name)
                .putExtra(EXTRA_SIZE, item.size)
                .putExtra(EXTRA_FOLDER, folder)
    }
}

// ---------------------------------------------------------------------------------------------
// Controls
// ---------------------------------------------------------------------------------------------

private enum class Panel { None, Audio, Subs, SubSize, SubFind, Speed, Info }

@Composable
private fun PlayerScreen(
    state: PlayerState,
    surfaceCallback: SurfaceHolder.Callback,
    onTogglePause: () -> Unit,
    onSeekBy: (Double) -> Unit,
    onSeekTo: (Double) -> Unit,
    onPickAudio: (Int) -> Unit,
    onPickSub: (Int) -> Unit,
    onSpeed: (Double) -> Unit,
    onSubScale: (Double) -> Unit,
    canPip: Boolean,
    onPip: () -> Unit,
    onAnswerDelete: (Boolean) -> Unit,
    onInfo: () -> Unit,
    onUpNext: (Int) -> Unit,
    onFindSubs: () -> Unit,
    onPickFound: (SubResult) -> Unit,
    onExternal: () -> Unit,
    onClose: () -> Unit,
    activity: ComponentActivity,
) {
    var show by remember { mutableStateOf(true) }
    var bump by remember { mutableStateOf(0) }
    var panel by remember { mutableStateOf(Panel.None) }
    var flash by remember { mutableStateOf("") }
    var locked by remember { mutableStateOf(false) }
    var lockHint by remember { mutableStateOf(false) }
    var landscape by remember { mutableStateOf(true) }
    val tv = remember { isTv(activity) }
    // Focus is only moved for the user once they use a remote or keyboard, so touch screens never show focus rings.
    var keys by remember { mutableStateOf(tv) }
    val keyFocus = remember { FocusRequester() }
    val playFocus = remember { FocusRequester() }
    val unlockFocus = remember { FocusRequester() }
    val upNextFocus = remember { FocusRequester() }
    val keepFocus = remember { FocusRequester() }

    fun poke() { bump++ }

    fun unlock() {
        locked = false
        lockHint = false
        activity.requestedOrientation = if (landscape) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        show = true
        poke()
    }

    // Auto-hide controls a few seconds after the last touch, but never while paused or a panel is open.
    LaunchedEffect(show, bump, state.paused, panel) {
        if (show && !state.paused && panel == Panel.None) {
            delay(4000)
            show = false
        }
    }
    LaunchedEffect(flash) {
        if (flash.isNotEmpty()) {
            delay(700)
            flash = ""
        }
    }
    // While locked, a touch only shows the Unlock button for a moment.
    LaunchedEffect(lockHint) {
        if (lockHint) {
            delay(2500)
            lockHint = false
        }
    }

    // The PiP window is too small for controls: show only the picture.
    LaunchedEffect(state.inPip) {
        if (state.inPip) {
            panel = Panel.None
            show = false
        }
    }

    // Remote focus: the picture takes the keys while the controls are hidden; Play gets focus when they appear.
    LaunchedEffect(show, locked, panel, keys) {
        if (!keys || panel != Panel.None) return@LaunchedEffect
        runCatching { if (show && !locked) playFocus.requestFocus() else keyFocus.requestFocus() }
    }
    LaunchedEffect(lockHint, keys) {
        if (keys && lockHint) runCatching { unlockFocus.requestFocus() }
    }
    LaunchedEffect(state.upNext, keys) {
        if (keys && state.upNext.isNotEmpty()) runCatching { upNextFocus.requestFocus() }
    }
    LaunchedEffect(state.askDelete, keys) {
        if (keys && state.askDelete.isNotEmpty()) runCatching { keepFocus.requestFocus() }
    }
    LaunchedEffect(state.subLoaded) { if (panel == Panel.SubFind) panel = Panel.None }

    BackHandler(enabled = panel != Panel.None) { panel = Panel.None }
    // Locked means locked: Back shows the Unlock button instead of leaving the player.
    BackHandler(enabled = locked) { lockHint = true }

    Box(
        Modifier.fillMaxSize().background(Color.Black).onPreviewKeyEvent { e ->
            // A remote or keyboard key turns on focus rings and keeps the controls up a little longer.
            // Volume keys don't count: phones send those too.
            if (e.key in NAV_KEYS) keys = true
            poke()
            false
        },
    ) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { c -> SurfaceView(c).also { it.holder.addCallback(surfaceCallback) } },
            onRelease = { it.holder.removeCallback(surfaceCallback) },
        )

        // Gesture layer: tap toggles controls, double tap seeks, vertical drag changes brightness (left) or volume (right).
        if (!state.inPip) Box(
            Modifier.fillMaxSize()
                .focusRequester(keyFocus)
                .onKeyEvent { e ->
                    if (e.type != KeyEventType.KeyDown) return@onKeyEvent false
                    if (locked) {
                        lockHint = true
                        return@onKeyEvent true
                    }
                    when (e.key) {
                        Key.DirectionLeft -> { onSeekBy(-10.0); flash = "-10 s"; true }
                        Key.DirectionRight -> { onSeekBy(10.0); flash = "+10 s"; true }
                        Key.DirectionCenter, Key.Enter, Key.NumPadEnter, Key.DirectionUp, Key.DirectionDown -> { show = true; poke(); true }
                        else -> false
                    }
                }
                .focusable()
                .pointerInput(locked) {
                    if (locked) {
                        detectTapGestures(onTap = { lockHint = true }, onDoubleTap = { lockHint = true }, onLongPress = { lockHint = true })
                        return@pointerInput
                    }
                    detectTapGestures(
                        onTap = { if (panel != Panel.None) panel = Panel.None else show = !show },
                        onDoubleTap = { o ->
                            val back = o.x < size.width / 2
                            onSeekBy(if (back) -10.0 else 10.0)
                            flash = if (back) "-10 s" else "+10 s"
                        },
                    )
                }
                .pointerInput(locked) {
                    // No brightness or volume swipes while locked.
                    if (locked) return@pointerInput
                    var left = true
                    var acc = 0f
                    detectVerticalDragGestures(
                        onDragStart = { o -> left = o.x < size.width / 2; acc = 0f },
                        onVerticalDrag = { _, dy ->
                            acc += -dy / size.height
                            if (kotlin.math.abs(acc) > 0.02f) {
                                flash = if (left) adjustBrightness(activity, acc) else adjustVolume(activity, acc)
                                acc = 0f
                            }
                        },
                    )
                },
        )

        if (flash.isNotEmpty() && !state.inPip) {
            Text(
                flash, color = Paper, fontSize = 20.sp, fontWeight = FontWeight.Bold,
                modifier = Modifier.align(Alignment.Center).clip(RoundedCornerShape(12.dp)).background(Color(0xAA000000)).padding(horizontal = 18.dp, vertical = 10.dp),
            )
        }

        if (state.buffering && state.error.isEmpty()) {
            CircularProgressIndicator(Modifier.align(Alignment.Center), color = Amber)
        }

        if (state.error.isNotEmpty() && !state.inPip) {
            Column(
                Modifier.align(Alignment.Center).widthIn(max = 420.dp).clip(RoundedCornerShape(14.dp)).background(PanelC).padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(state.error, color = Paper, fontSize = 14.sp, textAlign = TextAlign.Center)
                Spacer(Modifier.height(14.dp))
                Button(modifier = Modifier.focusRing(), onClick = onExternal, colors = ButtonDefaults.buttonColors(containerColor = Amber, contentColor = Ink)) { Text("Open in another app") }
                TextButton(modifier = Modifier.focusRing(), onClick = onClose) { Text("Close", color = Muted) }
            }
        }

        if (locked && lockHint && !state.inPip) {
            Row(
                Modifier.align(Alignment.TopCenter).padding(top = 16.dp).clip(RoundedCornerShape(24.dp)).background(Color(0xCC000000)).padding(horizontal = 14.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Screen locked", color = Muted, fontSize = 13.sp)
                TextButton(modifier = Modifier.focusRequester(unlockFocus).focusRing(), onClick = { unlock() }) { Text("Unlock", color = Amber, fontWeight = FontWeight.Bold) }
            }
        }

        if (show && !locked && state.error.isEmpty() && !state.inPip) {
            // Top bar
            Row(
                Modifier.align(Alignment.TopCenter).fillMaxWidth().background(Color(0x99000000)).padding(horizontal = 8.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(modifier = Modifier.focusRing(), onClick = onClose) { Text("Back", color = Amber) }
                Text(state.title, color = Paper, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(horizontal = 6.dp))
                if (!tv) TextButton(modifier = Modifier.focusRing(), onClick = {
                    landscape = !landscape
                    locked = false
                    activity.requestedOrientation = if (landscape) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                    poke()
                }) { Text("Rotate", color = Muted) }
                if (!tv) TextButton(modifier = Modifier.focusRing(), onClick = {
                    // Lock the screen: hide the controls, ignore every gesture and keep the current rotation.
                    locked = true
                    lockHint = true
                    show = false
                    panel = Panel.None
                    activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LOCKED
                }) { Text("Lock", color = Muted) }
                if (canPip && !tv) TextButton(modifier = Modifier.focusRing(), onClick = onPip) { Text("PiP", color = Muted) }
                if (state.hdr != HdrKind.Sdr) {
                    Text(
                        state.hdr.label, color = Ink, fontSize = 11.sp, fontWeight = FontWeight.Bold,
                        modifier = Modifier.clip(RoundedCornerShape(4.dp)).background(Amber).padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
                TextButton(modifier = Modifier.focusRing(), onClick = { onInfo(); panel = Panel.Info; poke() }) { Text("Info", color = Muted) }
                TextButton(modifier = Modifier.focusRing(), onClick = { panel = Panel.Audio; poke() }) { Text("Audio", color = Muted) }
                TextButton(modifier = Modifier.focusRing(), onClick = { panel = Panel.Subs; poke() }) { Text("Subtitles", color = Muted) }
                TextButton(modifier = Modifier.focusRing(), onClick = { panel = Panel.Speed; poke() }) { Text(speedLabel(state.speed), color = if (state.speed == 1.0) Muted else Amber) }
            }

            // Centre transport
            Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(18.dp)) {
                RoundBtn("-10") { onSeekBy(-10.0); poke() }
                RoundBtn(if (state.paused) "Play" else "Pause", big = true, modifier = Modifier.focusRequester(playFocus)) { onTogglePause(); poke() }
                RoundBtn("+10") { onSeekBy(10.0); poke() }
            }

            // Bottom seek bar
            var drag by remember { mutableFloatStateOf(-1f) }
            val dur = state.duration
            Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(Color(0x99000000)).padding(horizontal = 16.dp, vertical = 6.dp)) {
                Slider(
                    value = if (drag >= 0f) drag else state.pos.toFloat().coerceIn(0f, maxOf(dur.toFloat(), 0.001f)),
                    onValueChange = { drag = it; poke() },
                    onValueChangeFinished = { if (drag >= 0f) onSeekTo(drag.toDouble()); drag = -1f; poke() },
                    valueRange = 0f..maxOf(dur.toFloat(), 0.001f),
                    enabled = dur > 0,
                    colors = SliderDefaults.colors(thumbColor = Amber, activeTrackColor = Amber, inactiveTrackColor = Raised, disabledThumbColor = Dim, disabledActiveTrackColor = Dim, disabledInactiveTrackColor = Raised),
                )
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(formatTime(if (drag >= 0f) drag.toDouble() else state.pos), color = Paper, fontSize = 12.sp)
                    Text(formatTime(dur), color = Muted, fontSize = 12.sp)
                }
            }
        }

        if (state.upNext.isNotEmpty() && !locked && !state.inPip && state.error.isEmpty()) {
            Column(
                Modifier.align(Alignment.BottomEnd).padding(24.dp).widthIn(max = 360.dp).clip(RoundedCornerShape(14.dp)).background(PanelC).padding(16.dp),
            ) {
                Text("Next episode in ${state.upNextIn} s", color = Muted, fontSize = 12.sp)
                Text(state.upNext, color = Paper, fontSize = 15.sp, fontWeight = FontWeight.Bold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(10.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Button(modifier = Modifier.focusRequester(upNextFocus).focusRing(), onClick = { onUpNext(1) }, colors = ButtonDefaults.buttonColors(containerColor = Amber, contentColor = Ink)) { Text("Play now") }
                    TextButton(modifier = Modifier.focusRing(), onClick = { onUpNext(0) }) { Text("Cancel", color = Muted) }
                }
                if (state.upNextDelete.isNotEmpty()) {
                    TextButton(modifier = Modifier.focusRing(), onClick = { onUpNext(2) }) { Text("Delete this download (${state.upNextDelete}) and play next", color = Amber) }
                }
            }
        }

        if (state.askDelete.isNotEmpty() && !locked && !state.inPip && state.error.isEmpty()) {
            Column(
                Modifier.align(Alignment.Center).widthIn(max = 420.dp).clip(RoundedCornerShape(14.dp)).background(PanelC).padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("Finished. Delete the download to free ${state.askDelete}?", color = Paper, fontSize = 15.sp, textAlign = TextAlign.Center)
                Text("It stays in your Drive.", color = Muted, fontSize = 12.sp)
                Spacer(Modifier.height(14.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Button(modifier = Modifier.focusRing(), onClick = { onAnswerDelete(true) }, colors = ButtonDefaults.buttonColors(containerColor = Amber, contentColor = Ink)) { Text("Delete") }
                    TextButton(modifier = Modifier.focusRequester(keepFocus).focusRing(), onClick = { onAnswerDelete(false) }) { Text("Keep", color = Muted) }
                }
            }
        }

        if (!state.inPip && !locked) when (panel) {
            Panel.None -> {}
            Panel.Audio -> {
                val list = state.tracks.filter { it.kind == TrackKind.Audio }
                PickerPanel("Audio", list.map { trackLabel(it) to it.selected }, "No other audio tracks", { panel = Panel.None }, autoFocus = keys) { i ->
                    onPickAudio(list[i].id); panel = Panel.None
                }
            }
            Panel.Subs -> {
                val list = state.tracks.filter { it.kind == TrackKind.Sub }
                val canFind = SubSearch.available
                val actions = listOfNotNull("Text size: ${subScaleLabel(state.subScale)}", "Find subtitles online".takeIf { canFind })
                val rows = actions.map { it to false } + listOf("Off" to list.none { it.selected }) + list.map { trackLabel(it) to it.selected }
                PickerPanel("Subtitles", rows, "", { panel = Panel.None }, autoFocus = keys) { i ->
                    when {
                        i == 0 -> { panel = Panel.SubSize }
                        canFind && i == 1 -> { onFindSubs(); panel = Panel.SubFind }
                        i == actions.size -> { onPickSub(0); panel = Panel.None }
                        else -> { onPickSub(list[i - actions.size - 1].id); panel = Panel.None }
                    }
                }
            }
            Panel.SubSize -> {
                val rows = SUB_SCALES.map { subScaleLabel(it) to (kotlin.math.abs(it - state.subScale) < 0.001) }
                PickerPanel("Subtitle size", rows, "", { panel = Panel.None }, autoFocus = keys) { i ->
                    onSubScale(SUB_SCALES[i]); panel = Panel.None
                }
            }
            Panel.Info -> InfoPanel(state.info) { panel = Panel.None }
            Panel.SubFind -> SubFindPanel(state, onRetry = onFindSubs, onPick = onPickFound) { panel = Panel.None }
            Panel.Speed -> {
                PickerPanel("Playback speed", SPEEDS.map { speedLabel(it) to (it == state.speed) }, "", { panel = Panel.None }, autoFocus = keys) { i ->
                    onSpeed(SPEEDS[i]); panel = Panel.None
                }
            }
        }
    }
}

@Composable
private fun RoundBtn(label: String, big: Boolean = false, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val s = if (big) 72.dp else 52.dp
    Box(
        modifier.size(s).focusRing(RoundedCornerShape(50)).clip(RoundedCornerShape(50)).background(if (big) Amber else Color(0xCC262A34)).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = if (big) Ink else Paper, fontWeight = FontWeight.Bold, fontSize = if (big) 15.sp else 14.sp)
    }
}

private val NAV_KEYS = setOf(
    Key.DirectionUp, Key.DirectionDown, Key.DirectionLeft, Key.DirectionRight, Key.DirectionCenter, Key.Enter, Key.NumPadEnter, Key.Tab,
)

@Composable
private fun PickerPanel(
    title: String,
    rows: List<Pair<String, Boolean>>,
    empty: String,
    onDismiss: () -> Unit,
    autoFocus: Boolean = false,
    onPick: (Int) -> Unit,
) {
    // With a remote, start on the current choice (or the first row).
    val first = remember { FocusRequester() }
    val start = rows.indexOfFirst { it.second }.coerceAtLeast(0)
    LaunchedEffect(Unit) { if (autoFocus) runCatching { first.requestFocus() } }
    Box(Modifier.fillMaxSize().background(Color(0x88000000)).clickable(onClick = onDismiss), contentAlignment = Alignment.CenterEnd) {
        Column(
            Modifier.fillMaxHeight().widthIn(min = 240.dp, max = 340.dp).background(PanelC).clickable(enabled = false) {}.padding(vertical = 12.dp),
        ) {
            Text(title, color = Paper, fontWeight = FontWeight.Bold, fontSize = 17.sp, modifier = Modifier.padding(horizontal = 18.dp, vertical = 8.dp))
            if (rows.isEmpty() && empty.isNotEmpty()) Text(empty, color = Muted, fontSize = 13.sp, modifier = Modifier.padding(18.dp))
            LazyColumn {
                items(rows.size) { i ->
                    val (label, selected) = rows[i]
                    Row(
                        Modifier.fillMaxWidth().then(if (i == start) Modifier.focusRequester(first) else Modifier)
                            .focusRing(RoundedCornerShape(0.dp)).clickable { onPick(i) }.padding(horizontal = 18.dp, vertical = 13.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(label, color = if (selected) Amber else Paper, fontSize = 15.sp, modifier = Modifier.weight(1f))
                        if (selected) Text("\u2713", color = Amber, fontWeight = FontWeight.Bold)
                    }
                }
            }
        }
    }
}

@Composable
private fun SubFindPanel(state: PlayerState, onRetry: () -> Unit, onPick: (SubResult) -> Unit, onDismiss: () -> Unit) {
    Box(Modifier.fillMaxSize().background(Color(0x88000000)).clickable(onClick = onDismiss), contentAlignment = Alignment.CenterEnd) {
        Column(
            Modifier.fillMaxHeight().widthIn(min = 280.dp, max = 420.dp).background(PanelC).clickable(enabled = false) {}.padding(vertical = 12.dp),
        ) {
            Text("Find subtitles", color = Paper, fontWeight = FontWeight.Bold, fontSize = 17.sp, modifier = Modifier.padding(horizontal = 18.dp, vertical = 8.dp))
            if (state.subNote.isNotEmpty()) Text(state.subNote, color = Muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 18.dp, vertical = 4.dp))
            if (state.subBusy) {
                CircularProgressIndicator(Modifier.padding(18.dp).size(28.dp), color = Amber)
            } else if (state.subResults.isEmpty()) {
                Text("No subtitles found for this video.", color = Muted, fontSize = 13.sp, modifier = Modifier.padding(18.dp))
                TextButton(onClick = onRetry, modifier = Modifier.padding(horizontal = 8.dp).focusRing()) { Text("Search again", color = Amber) }
            }
            if (!state.subBusy) LazyColumn {
                items(state.subResults) { r ->
                    Column(Modifier.fillMaxWidth().focusRing(RoundedCornerShape(0.dp)).clickable { onPick(r) }.padding(horizontal = 18.dp, vertical = 10.dp)) {
                        val tags = listOfNotNull(
                            languageName(r.lang).ifEmpty { r.lang.uppercase() }.ifEmpty { null },
                            "matches this file".takeIf { r.exact },
                            "SDH".takeIf { r.hearingImpaired },
                            r.provider,
                        )
                        Text(r.release.ifEmpty { "Subtitle" }, color = if (r.exact) Amber else Paper, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(tags.joinToString(" \u00B7 "), color = Muted, fontSize = 12.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun InfoPanel(rows: List<Pair<String, String>>, onDismiss: () -> Unit) {
    Box(Modifier.fillMaxSize().background(Color(0x88000000)).clickable(onClick = onDismiss), contentAlignment = Alignment.CenterEnd) {
        Column(
            Modifier.fillMaxHeight().widthIn(min = 260.dp, max = 380.dp).background(PanelC).clickable(enabled = false) {}.padding(vertical = 12.dp),
        ) {
            Text("Info", color = Paper, fontWeight = FontWeight.Bold, fontSize = 17.sp, modifier = Modifier.padding(horizontal = 18.dp, vertical = 8.dp))
            if (rows.isEmpty()) Text("Nothing to show yet.", color = Muted, fontSize = 13.sp, modifier = Modifier.padding(18.dp))
            LazyColumn {
                items(rows) { (label, value) ->
                    // Focusable so a remote can scroll the list.
                    Column(Modifier.fillMaxWidth().focusRing(RoundedCornerShape(0.dp)).focusable().padding(horizontal = 18.dp, vertical = 7.dp)) {
                        Text(label, color = Muted, fontSize = 12.sp)
                        Text(value, color = Paper, fontSize = 14.sp)
                    }
                }
            }
        }
    }
}

private fun adjustBrightness(activity: ComponentActivity, delta: Float): String {
    val lp = activity.window.attributes
    val cur = if (lp.screenBrightness < 0) 0.5f else lp.screenBrightness
    lp.screenBrightness = (cur + delta).coerceIn(0.02f, 1f)
    activity.window.attributes = lp
    return "Brightness ${(lp.screenBrightness * 100).toInt()}%"
}

private fun adjustVolume(activity: ComponentActivity, delta: Float): String {
    val am = activity.getSystemService(AudioManager::class.java) ?: return ""
    val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
    val cur = am.getStreamVolume(AudioManager.STREAM_MUSIC)
    val next = (cur + (delta * max * 1.5f).let { if (it > 0) kotlin.math.ceil(it) else kotlin.math.floor(it) }.toInt()).coerceIn(0, max)
    am.setStreamVolume(AudioManager.STREAM_MUSIC, next, 0)
    return "Volume ${next * 100 / max}%"
}
