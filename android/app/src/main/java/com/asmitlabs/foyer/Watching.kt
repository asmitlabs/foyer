package com.asmitlabs.foyer

import android.content.SharedPreferences
import org.json.JSONObject

/** A video left part-way through, for the library's Continue watching row. */
data class Resume(
    val id: String,
    val name: String,
    val size: Long,
    val folder: String,
    val owner: String,
    val pos: Long,
    val duration: Long,
    val updated: Long,
)

/**
 * Details for the resume positions the player already saves ("r:<id>"), kept beside them as "rm:<id>"
 * so the library can list them without asking Drive (which also makes the row work offline).
 */
object Watching {
    private const val MAX = 12

    private fun key(id: String) = "rm:$id"

    fun save(prefs: SharedPreferences, r: Resume) {
        val j = JSONObject()
            .put("id", r.id).put("name", r.name).put("size", r.size).put("folder", r.folder).put("owner", r.owner)
            .put("pos", r.pos).put("duration", r.duration).put("updated", r.updated)
        prefs.edit().putString(key(r.id), j.toString()).apply()
    }

    fun remove(prefs: SharedPreferences, id: String) {
        prefs.edit().remove(key(id)).apply()
    }

    /** Newest first, only the signed-in account's, and only while a resume position still exists. */
    fun list(prefs: SharedPreferences, owner: String): List<Resume> = prefs.all.entries
        .filter { it.key.startsWith("rm:") }
        .mapNotNull { e ->
            runCatching {
                val j = JSONObject(e.value as String)
                Resume(
                    j.getString("id"), j.optString("name"), j.optLong("size", -1), j.optString("folder"), j.optString("owner"),
                    j.optLong("pos"), j.optLong("duration"), j.optLong("updated"),
                )
            }.getOrNull()
        }
        .filter { it.owner == owner && prefs.contains(resumeKey(it.id)) }
        .sortedByDescending { it.updated }
        .take(MAX)
}
