package com.asmitlabs.foyer

import android.app.Application
import android.content.Intent
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import org.json.JSONArray

enum class Stage { SignedOut, Ready }

class Vm(app: Application) : AndroidViewModel(app) {
    private val prefs = app.getSharedPreferences("foyer", 0)

    var stage by mutableStateOf(if (Auth.signedIn) Stage.Ready else Stage.SignedOut)
    var busy by mutableStateOf(false)
    var error by mutableStateOf("")
    var note by mutableStateOf("")

    val path = mutableStateListOf<Pair<String, String>>()
    var items by mutableStateOf<List<Item>>(emptyList())
    var loading by mutableStateOf(false)
    var loadError by mutableStateOf("")
    var filter by mutableStateOf("")
    var libraries by mutableStateOf(loadLibraries())
    var posters by mutableStateOf(prefs.getBoolean("posters", true))

    val metas = mutableStateMapOf<String, Meta>()
    private val asked = HashSet<String>()
    private val gate = Semaphore(3)
    private var generation = 0

    val key: String get() = path.lastOrNull()?.first ?: "home"
    val hasTmdb: Boolean get() = BuildConfig.TMDB_KEY.isNotEmpty()

    init {
        if (stage == Stage.Ready) load()
    }

    private fun loadLibraries(): List<Pair<String, String>> = runCatching {
        val a = JSONArray(prefs.getString("libraries", "[]"))
        (0 until a.length()).map { a.getJSONArray(it).let { p -> p.getString(0) to p.getString(1) } }
    }.getOrDefault(emptyList())

    private fun saveLibraries() {
        val a = JSONArray()
        libraries.forEach { a.put(JSONArray().put(it.first).put(it.second)) }
        prefs.edit().putString("libraries", a.toString()).apply()
    }

    fun signInFinished(message: String?) {
        busy = false
        if (message == null) {
            error = ""
            stage = Stage.Ready
            path.clear()
            load()
        } else {
            error = message
        }
    }

    fun signOut() {
        Auth.signOut()
        ProxyHost.stop()
        path.clear()
        items = emptyList()
        generation++
        stage = Stage.SignedOut
    }

    fun load() {
        val k = key
        val libs = libraries
        generation++
        loading = true
        loadError = ""
        viewModelScope.launch {
            try {
                val t = Auth.token()
                val list = if (k == "home") Drive.home(t, libs) else Drive.children(t, k)
                if (k == key) items = list
            } catch (e: Exception) {
                if (k == key) {
                    items = emptyList()
                    loadError = e.message ?: "Could not load this folder"
                }
            } finally {
                if (k == key) loading = false
            }
        }
    }

    fun open(it: Item) {
        path.add(it.id to it.name)
        filter = ""
        items = emptyList()
        load()
    }

    fun up(): Boolean {
        if (path.isEmpty()) return false
        path.removeAt(path.size - 1)
        filter = ""
        items = emptyList()
        load()
        return true
    }

    fun addLibrary(it: Item) {
        if (libraries.none { l -> l.first == it.id }) libraries = libraries + (it.id to it.name)
        saveLibraries()
    }

    fun removeLibrary(it: Item) {
        libraries = libraries.filter { l -> l.first != it.id }
        saveLibraries()
        if (path.isEmpty()) load()
    }

    fun showPosters(on: Boolean) {
        posters = on
        prefs.edit().putBoolean("posters", on).apply()
    }

    /** Looks up a poster for one item, once. Results are remembered on the phone. */
    fun want(item: Item) {
        if (!posters || !hasTmdb) return
        val g = MetaTools.guess(item.name, !item.isDir)
        if (g.episode || MetaTools.isGeneric(item.name)) return
        val k = MetaTools.key(g)
        if (metas.containsKey(k) || !asked.add(k)) return
        val cached = prefs.getString("m:$k", null)
        if (cached != null) {
            if (cached.isNotEmpty()) Meta.fromJson(cached)?.let { metas[k] = it }
            return
        }
        viewModelScope.launch {
            try {
                gate.withPermit {
                    val m = MetaTools.lookup(g)
                    withContext(Dispatchers.Main) {
                        if (m != null) metas[k] = m
                    }
                    prefs.edit().putString("m:$k", m?.toJson() ?: "").apply()
                }
            } catch (e: Exception) {
                asked.remove(k)
            }
        }
    }

    fun play(item: Item) {
        val ctx = getApplication<Application>()
        val url = ProxyHost.urlFor(ctx, item)
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(Uri.parse(url), "video/*")
            .putExtra("title", item.name)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            ctx.startActivity(intent)
            note = "Opening ${item.name}"
        } catch (e: Exception) {
            note = "No video player found. Install VLC, mpv or MX Player and try again."
        }
    }
}
