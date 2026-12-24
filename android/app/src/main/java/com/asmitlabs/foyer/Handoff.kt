package com.asmitlabs.foyer

import android.content.Context
import android.content.Intent
import android.net.Uri

/** Hands a stream to whatever video player app the user has installed. */
object Handoff {
    fun open(ctx: Context, url: String, title: String): Boolean {
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(Uri.parse(url), "video/*")
            .putExtra("title", title)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            ctx.startActivity(intent)
            true
        } catch (e: Exception) {
            false
        }
    }
}
