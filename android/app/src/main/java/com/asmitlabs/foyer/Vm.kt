package com.asmitlabs.foyer

import android.app.Application
import android.content.Intent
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
    var builtIn by mutableStateOf(prefs.getBoolean("builtin", true))
    var pip by mutableStateOf(prefs.getBoolean(PREF_PIP, true))
    var backgroundPlay by mutableStateOf(prefs.getBoolean(PREF_BACKGROUND, true))

    // Downloads
    var showDownloads by mutableStateOf(false)
    var plan by mutableStateOf<DlPlan?>(null)
    var planTitle by mutableStateOf("")
    private var planFolder = ""
    var deleteAsk by mutableStateOf<List<Dl>>(emptyList())
    var askSignOut by mutableStateOf(false)
    var wifiOnly by mutableStateOf(prefs.getBoolean(PREF_DL_WIFI_ONLY, true))
    var afterWatch by mutableStateOf(AfterWatch.of(prefs.getString(PREF_DL_AFTER, null)))

    /** Videos left part-way through, newest first. */
    var continueWatching by mutableStateOf<List<Resume>>(emptyList())

    val metas = mutableStateMapOf<String, Meta>()
    private val asked = HashSet<String>()
    private val gate = Semaphore(3)
    private var generation = 0

    val key: String get() = path.lastOrNull()?.first ?: "home"
    val hasTmdb: Boolean get() = BuildConfig.TMDB_KEY.isNotEmpty()

    init {
        Downloads.init(app)
        refreshContinue()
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
            refreshContinue()
            load()
        } else {
            error = message
        }
    }

    /** [deleteDownloads] removes this account's downloads; otherwise they stay, paused, for when it signs in again. */
    fun signOut(deleteDownloads: Boolean = false) {
        askSignOut = false
        val owner = Auth.email
        if (deleteDownloads) Downloads.deleteAllOf(owner) else Downloads.pauseAllOf(owner)
        showDownloads = false
        continueWatching = emptyList()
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
                    val msg = e.message ?: "Could not load this folder"
                    loadError = if (Downloads.mine().any { it.status == DlStatus.Done }) "$msg. Your downloads still play offline: tap Downloads." else msg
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

    /** Plays with the player the user chose: Foyer's own by default, or another app. */
    fun play(item: Item) {
        if (builtIn) playBuiltIn(item) else playExternal(item)
    }

    /** [folder] lets the player offer the next episode. */
    fun playBuiltIn(item: Item, folder: String = currentFolder()) {
        val ctx = getApplication<Application>()
        try {
            ctx.startActivity(PlayerActivity.intent(ctx, item, folder).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            note = "Opening ${item.name}"
        } catch (e: Exception) {
            playExternal(item)
        }
    }

    fun playExternal(item: Item) {
        val ctx = getApplication<Application>()
        val url = ProxyHost.urlFor(ctx, item)
        note = if (Handoff.open(ctx, url, item.name)) "Opening ${item.name}"
        else "No video player found. Install VLC, mpv or MX Player and try again."
    }

    fun useBuiltIn(on: Boolean) {
        builtIn = on
        prefs.edit().putBoolean("builtin", on).apply()
    }

    fun usePip(on: Boolean) {
        pip = on
        prefs.edit().putBoolean(PREF_PIP, on).apply()
    }

    fun useBackgroundPlay(on: Boolean) {
        backgroundPlay = on
        prefs.edit().putBoolean(PREF_BACKGROUND, on).apply()
    }

    // ---- Downloads ----

    /** Shows what downloading [item] takes before anything starts. */
    fun askDownload(item: Item, folder: String = currentFolder()) {
        planTitle = item.name
        planFolder = folder
        plan = Downloads.plan(listOf(item))
    }

    /** The videos directly inside [folder] (a season, say), with their total size, before anything starts. */
    fun askDownloadFolder(folder: Item) {
        note = "Checking ${folder.name}..."
        viewModelScope.launch {
            try {
                val kids = Drive.children(Auth.token(), folder.id)
                planTitle = folder.name
                planFolder = folder.id
                plan = Downloads.plan(kids)
                note = ""
            } catch (e: Exception) {
                note = e.message ?: "Could not read this folder"
            }
        }
    }

    fun confirmDownload(items: List<Item>) {
        plan = null
        if (items.isEmpty()) return
        Downloads.enqueue(getApplication(), items, planFolder)
        note = if (items.size == 1) "Downloading ${items[0].name}" else "Downloading ${items.size} videos"
    }

    fun confirmDelete() {
        deleteAsk.forEach { Downloads.delete(it.id) }
        deleteAsk = emptyList()
    }

    fun useWifiOnly(on: Boolean) {
        wifiOnly = on
        prefs.edit().putBoolean(PREF_DL_WIFI_ONLY, on).apply()
        Downloads.resumeQueue(getApplication())
    }

    fun useAfterWatch(a: AfterWatch) {
        afterWatch = a
        prefs.edit().putString(PREF_DL_AFTER, a.key).apply()
    }

    // ---- OpenSubtitles account (optional: raises its daily download limit) ----

    var askOsSignIn by mutableStateOf(false)
    var osBusy by mutableStateOf(false)
    var osError by mutableStateOf("")
    var osUser by mutableStateOf(prefs.getString(OpenSubtitles.PREF_USER, null).takeIf { prefs.contains(OpenSubtitles.PREF_TOKEN) }.orEmpty())

    fun osSignIn(username: String, password: String) {
        osBusy = true
        osError = ""
        viewModelScope.launch {
            try {
                OpenSubtitles(getApplication()).signIn(username.trim(), password)
                osUser = username.trim()
                askOsSignIn = false
                note = "Signed in to OpenSubtitles as $osUser"
            } catch (e: Exception) {
                osError = e.message ?: "OpenSubtitles sign-in failed"
            } finally {
                osBusy = false
            }
        }
    }

    fun osSignOut() {
        OpenSubtitles(getApplication()).signOut()
        osUser = ""
        note = "Signed out of OpenSubtitles"
    }

    fun playDownload(d: Dl) = playBuiltIn(Item(d.id, d.name, "video/*", d.size, ""), d.folder)

    fun refreshContinue() {
        continueWatching = Watching.list(prefs, Auth.email)
    }

    fun playResume(r: Resume) = playBuiltIn(Item(r.id, r.name, "video/*", r.size, ""), r.folder)

    /** Takes a video off the row; its resume position stays. */
    fun forget(r: Resume) {
        Watching.remove(prefs, r.id)
        refreshContinue()
    }

    /** The folder being browsed, or "" at home. */
    fun currentFolder(): String = path.lastOrNull()?.first.orEmpty()
}
