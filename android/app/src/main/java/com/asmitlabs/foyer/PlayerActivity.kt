package com.asmitlabs.foyer

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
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
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import dev.jdtech.mpv.MPVLib
import dev.jdtech.mpv.MPVLib.MpvEvent
import dev.jdtech.mpv.MPVLib.MpvFormat
import kotlinx.coroutines.delay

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

    private val prefs by lazy { getSharedPreferences("foyer", Context.MODE_PRIVATE) }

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
            url = ProxyHost.urlFor(this, it)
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
        } catch (e: Throwable) {
            fallBack(it, e.message)
            return
        }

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
        val saved = prefs.getLong(resumeKey(item!!.id), 0L).toDouble()
        val start = resumeStart(saved, 0.0)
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
    }

    /** id 0 turns subtitles off. */
    private fun setSub(id: Int) {
        live()?.setPropertyString("sid", if (id == 0) "no" else id.toString())
    }

    private fun setSpeed(s: Double) {
        live()?.setPropertyDouble("speed", s)
    }

    // ---- Events from mpv. These arrive on mpv's own thread, so hop to main. ----

    override fun event(eventId: Int) {
        if (eventId == MpvEvent.MPV_EVENT_FILE_LOADED) main.post { refreshTracks(); applyHdr() }
    }

    private var hdrDisplay = DisplayHdr.NONE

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
        val video = classifyVideo(m.getPropertyString("video-params/primaries"), m.getPropertyString("video-params/gamma"))
        val decision = decideHdr(hdrDisplay, video)
        for ((k, v) in decision.options) runCatching { m.setPropertyString(k, v) }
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
                    state.pos = value
                    state.buffering = false
                    saveResumeThrottled()
                }
                "duration" -> state.duration = value
                "speed" -> state.speed = value
            }
        }
    }

    override fun eventProperty(property: String, value: Boolean) {
        main.post {
            when (property) {
                "pause" -> state.paused = value
                "paused-for-cache" -> state.buffering = value
            }
        }
    }

    override fun eventProperty(property: String, value: Long) {
        if (property == "track-list/count") main.post { refreshTracks() }
    }

    override fun eventProperty(property: String, value: String) {
        if (property == "aid" || property == "sid") main.post { refreshTracks() }
    }

    private fun refreshTracks() {
        val m = live() ?: return
        val count = m.getPropertyInt("track-list/count") ?: return
        state.tracks = parseTracks(count) { m.getPropertyString(it) }
    }

    // ---- Resume position ----

    private fun saveResumeThrottled() {
        val now = System.currentTimeMillis()
        if (now - lastSaved < 5000) return
        lastSaved = now
        saveResume()
    }

    private fun saveResume() {
        val it = item ?: return
        if (!started || state.duration <= 0.0) return
        val e = prefs.edit()
        if (state.pos < 10.0 || shouldClearResume(state.pos, state.duration)) e.remove(resumeKey(it.id))
        else e.putLong(resumeKey(it.id), state.pos.toLong())
        e.apply()
    }

    private fun clearResume() {
        item?.let { prefs.edit().remove(resumeKey(it.id)).apply() }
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
        val u = if (url.isNotEmpty()) url else runCatching { ProxyHost.urlFor(this, it) }.getOrDefault("")
        if (u.isEmpty() || !Handoff.open(this, u, it.name)) {
            Toast.makeText(this, "No video player app found. Install VLC, mpv or MX Player.", Toast.LENGTH_LONG).show()
        }
        destroyMpv()
        finish()
    }

    private fun openExternalAndFinish() {
        val it = item ?: return
        if (Handoff.open(this, url, it.name)) {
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

    override fun onStop() {
        super.onStop()
        saveResume()
        live()?.setPropertyBoolean("pause", true)
    }

    override fun onDestroy() {
        super.onDestroy()
        destroyMpv()
    }

    private fun destroyMpv() {
        if (destroyed) return
        destroyed = true
        main.removeCallbacksAndMessages(null)
        val m = mpv ?: return
        mpv = null
        runCatching { saveResumeFinal() }
        runCatching { m.removeObserver(this) }
        runCatching { m.command(arrayOf("stop")) }
        if (surfaceAttached) runCatching { m.detachSurface() }
        runCatching { m.destroy() }
        focusRequest?.let { r -> getSystemService(AudioManager::class.java)?.abandonAudioFocusRequest(r) }
        focusRequest = null
    }

    private fun saveResumeFinal() = saveResume()

    companion object {
        const val EXTRA_ID = "id"
        const val EXTRA_NAME = "name"
        const val EXTRA_SIZE = "size"

        fun intent(ctx: Context, item: Item): Intent =
            Intent(ctx, PlayerActivity::class.java)
                .putExtra(EXTRA_ID, item.id)
                .putExtra(EXTRA_NAME, item.name)
                .putExtra(EXTRA_SIZE, item.size)
    }
}

// ---------------------------------------------------------------------------------------------
// Controls
// ---------------------------------------------------------------------------------------------

private enum class Panel { None, Audio, Subs, Speed }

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
    onExternal: () -> Unit,
    onClose: () -> Unit,
    activity: ComponentActivity,
) {
    var show by remember { mutableStateOf(true) }
    var bump by remember { mutableStateOf(0) }
    var panel by remember { mutableStateOf(Panel.None) }
    var flash by remember { mutableStateOf("") }
    var locked by remember { mutableStateOf(false) }
    var landscape by remember { mutableStateOf(true) }

    fun poke() { bump++ }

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

    BackHandler(enabled = panel != Panel.None) { panel = Panel.None }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { c -> SurfaceView(c).also { it.holder.addCallback(surfaceCallback) } },
            onRelease = { it.holder.removeCallback(surfaceCallback) },
        )

        // Gesture layer: tap toggles controls, double tap seeks, vertical drag changes brightness (left) or volume (right).
        Box(
            Modifier.fillMaxSize()
                .pointerInput(Unit) {
                    detectTapGestures(
                        onTap = { if (panel != Panel.None) panel = Panel.None else show = !show },
                        onDoubleTap = { o ->
                            val back = o.x < size.width / 2
                            onSeekBy(if (back) -10.0 else 10.0)
                            flash = if (back) "-10 s" else "+10 s"
                        },
                    )
                }
                .pointerInput(Unit) {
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

        if (flash.isNotEmpty()) {
            Text(
                flash, color = Paper, fontSize = 20.sp, fontWeight = FontWeight.Bold,
                modifier = Modifier.align(Alignment.Center).clip(RoundedCornerShape(12.dp)).background(Color(0xAA000000)).padding(horizontal = 18.dp, vertical = 10.dp),
            )
        }

        if (state.buffering && state.error.isEmpty()) {
            CircularProgressIndicator(Modifier.align(Alignment.Center), color = Amber)
        }

        if (state.error.isNotEmpty()) {
            Column(
                Modifier.align(Alignment.Center).widthIn(max = 420.dp).clip(RoundedCornerShape(14.dp)).background(PanelC).padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(state.error, color = Paper, fontSize = 14.sp, textAlign = TextAlign.Center)
                Spacer(Modifier.height(14.dp))
                Button(onClick = onExternal, colors = ButtonDefaults.buttonColors(containerColor = Amber, contentColor = Ink)) { Text("Open in another app") }
                TextButton(onClick = onClose) { Text("Close", color = Muted) }
            }
        }

        if (show && state.error.isEmpty()) {
            // Top bar
            Row(
                Modifier.align(Alignment.TopCenter).fillMaxWidth().background(Color(0x99000000)).padding(horizontal = 8.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = onClose) { Text("Back", color = Amber) }
                Text(state.title, color = Paper, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(horizontal = 6.dp))
                TextButton(onClick = {
                    landscape = !landscape
                    locked = false
                    activity.requestedOrientation = if (landscape) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                    poke()
                }) { Text("Rotate", color = Muted) }
                TextButton(onClick = {
                    locked = !locked
                    activity.requestedOrientation = if (locked) ActivityInfo.SCREEN_ORIENTATION_LOCKED
                    else if (landscape) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                    poke()
                }) { Text(if (locked) "Unlock" else "Lock", color = if (locked) Amber else Muted) }
                TextButton(onClick = { panel = Panel.Audio; poke() }) { Text("Audio", color = Muted) }
                TextButton(onClick = { panel = Panel.Subs; poke() }) { Text("Subtitles", color = Muted) }
                TextButton(onClick = { panel = Panel.Speed; poke() }) { Text(speedLabel(state.speed), color = if (state.speed == 1.0) Muted else Amber) }
            }

            // Centre transport
            Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(18.dp)) {
                RoundBtn("-10") { onSeekBy(-10.0); poke() }
                RoundBtn(if (state.paused) "Play" else "Pause", big = true) { onTogglePause(); poke() }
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

        when (panel) {
            Panel.None -> {}
            Panel.Audio -> {
                val list = state.tracks.filter { it.kind == TrackKind.Audio }
                PickerPanel("Audio", list.map { trackLabel(it) to it.selected }, "No other audio tracks", { panel = Panel.None }) { i ->
                    onPickAudio(list[i].id); panel = Panel.None
                }
            }
            Panel.Subs -> {
                val list = state.tracks.filter { it.kind == TrackKind.Sub }
                val rows = listOf("Off" to list.none { it.selected }) + list.map { trackLabel(it) to it.selected }
                PickerPanel("Subtitles", rows, "", { panel = Panel.None }) { i ->
                    onPickSub(if (i == 0) 0 else list[i - 1].id); panel = Panel.None
                }
            }
            Panel.Speed -> {
                PickerPanel("Playback speed", SPEEDS.map { speedLabel(it) to (it == state.speed) }, "", { panel = Panel.None }) { i ->
                    onSpeed(SPEEDS[i]); panel = Panel.None
                }
            }
        }
    }
}

@Composable
private fun RoundBtn(label: String, big: Boolean = false, onClick: () -> Unit) {
    val s = if (big) 72.dp else 52.dp
    Box(
        Modifier.size(s).clip(RoundedCornerShape(50)).background(if (big) Amber else Color(0xCC262A34)).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = if (big) Ink else Paper, fontWeight = FontWeight.Bold, fontSize = if (big) 15.sp else 14.sp)
    }
}

@Composable
private fun PickerPanel(title: String, rows: List<Pair<String, Boolean>>, empty: String, onDismiss: () -> Unit, onPick: (Int) -> Unit) {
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
                        Modifier.fillMaxWidth().clickable { onPick(i) }.padding(horizontal = 18.dp, vertical = 13.dp),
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
