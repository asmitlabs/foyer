package com.asmitlabs.foyer

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.wifi.WifiManager
import android.os.IBinder
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat

/**
 * Connects the open player to its media notification and lock screen controls.
 * Everything here is used on the main thread only.
 */
object PlaybackBridge {
    interface Controls {
        fun play()
        fun pause()
        fun seekTo(seconds: Double)
        fun close()
    }

    var state: PlayerState? = null
    var controls: Controls? = null
    var onChange: (() -> Unit)? = null

    fun changed() {
        onChange?.invoke()
    }
}

/**
 * Keeps the built-in player's audio going while Foyer is in the background or the screen is off.
 * The video itself stays in PlayerActivity; this service only holds the app in the foreground,
 * shows the media notification and passes its buttons back to the player.
 */
class PlaybackService : Service() {
    private var session: MediaSession? = null
    private var wifi: WifiManager.WifiLock? = null
    private var shownPaused: Boolean? = null
    private var shownTitle = ""

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Playback", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
        )
        session = MediaSession(this, "Foyer").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() { PlaybackBridge.controls?.play() }
                override fun onPause() { PlaybackBridge.controls?.pause() }
                override fun onStop() { PlaybackBridge.controls?.close() }
                override fun onSeekTo(pos: Long) { PlaybackBridge.controls?.seekTo(pos / 1000.0) }
            })
            setSessionActivity(openPlayer())
            isActive = true
        }
        // Streaming from Drive with the screen off: keep Wi-Fi from dozing while audio plays.
        @Suppress("DEPRECATION")
        wifi = getSystemService(WifiManager::class.java)?.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "foyer:playback")
            ?.apply { setReferenceCounted(false) }
        PlaybackBridge.onChange = { refresh() }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_START) {
            // Started with startForegroundService, so go to the foreground before anything else.
            val ok = runCatching {
                ServiceCompat.startForeground(this, NOTIFICATION_ID, build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
            }.isSuccess
            if (!ok) {
                stopSelf()
                return START_NOT_STICKY
            }
        }
        val controls = PlaybackBridge.controls
        if (controls == null) {
            // The player is already gone (for example after the app was restarted).
            stopSelf()
            return START_NOT_STICKY
        }
        when (intent?.action) {
            ACTION_TOGGLE -> PlaybackBridge.state?.let { if (it.paused) controls.play() else controls.pause() }
            ACTION_CLOSE -> controls.close()
        }
        refresh()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        PlaybackBridge.onChange = null
        wifi?.let { if (it.isHeld) it.release() }
        wifi = null
        session?.isActive = false
        session?.release()
        session = null
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    /** Updates the lock screen controls, and the notification when its look changes. */
    private fun refresh() {
        val s = session ?: return
        val st = PlaybackBridge.state ?: return
        val title = titleOf(st)
        s.setMetadata(
            MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, (st.duration * 1000).toLong())
                .build(),
        )
        s.setPlaybackState(
            PlaybackState.Builder()
                .setActions(
                    PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE or
                        PlaybackState.ACTION_STOP or PlaybackState.ACTION_SEEK_TO,
                )
                .setState(
                    if (st.paused) PlaybackState.STATE_PAUSED else PlaybackState.STATE_PLAYING,
                    (st.pos * 1000).toLong(),
                    if (st.paused) 0f else st.speed.toFloat(),
                )
                .build(),
        )
        wifi?.let { if (st.paused && it.isHeld) it.release() else if (!st.paused && !it.isHeld) it.acquire() }
        if (shownPaused != st.paused || shownTitle != title) {
            shownPaused = st.paused
            shownTitle = title
            getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, build())
        }
    }

    private fun titleOf(st: PlayerState?) = st?.title?.takeIf { it.isNotBlank() } ?: getString(R.string.app_name)

    private fun build(): Notification {
        val st = PlaybackBridge.state
        val paused = st?.paused ?: true
        val toggle = Notification.Action.Builder(
            Icon.createWithResource(this, if (paused) android.R.drawable.ic_media_play else android.R.drawable.ic_media_pause),
            if (paused) "Play" else "Pause",
            action(ACTION_TOGGLE, 1),
        ).build()
        val close = Notification.Action.Builder(
            Icon.createWithResource(this, android.R.drawable.ic_menu_close_clear_cancel),
            "Stop",
            action(ACTION_CLOSE, 2),
        ).build()
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(titleOf(st))
            .setContentText(if (paused) "Paused" else "Playing")
            .setContentIntent(openPlayer())
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setOngoing(true)
            .setShowWhen(false)
            .addAction(toggle)
            .addAction(close)
            .setStyle(Notification.MediaStyle().setMediaSession(session?.sessionToken).setShowActionsInCompactView(0, 1))
            .build()
    }

    private fun action(name: String, code: Int): PendingIntent = PendingIntent.getService(
        this, code, Intent(this, PlaybackService::class.java).setAction(name),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    private fun openPlayer(): PendingIntent = PendingIntent.getActivity(
        this, 0,
        Intent(this, PlayerActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

    companion object {
        private const val CHANNEL = "playback"
        private const val NOTIFICATION_ID = 2
        private const val ACTION_START = "start"
        private const val ACTION_TOGGLE = "toggle"
        private const val ACTION_CLOSE = "close"

        /** Call while the player is on screen: Android won't let a hidden app start this later. */
        fun start(ctx: Context): Boolean = runCatching {
            ContextCompat.startForegroundService(ctx, Intent(ctx, PlaybackService::class.java).setAction(ACTION_START))
        }.isSuccess

        fun stop(ctx: Context) {
            ctx.stopService(Intent(ctx, PlaybackService::class.java))
        }
    }
}
