@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class, androidx.compose.material3.ExperimentalMaterial3Api::class)

package com.asmitlabs.foyer

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage

val Ink = Color(0xFF15171D)
val PanelC = Color(0xFF1C1F27)
val Raised = Color(0xFF262A34)
val Paper = Color(0xFFF4F1EA)
val Amber = Color(0xFFF2A93B)
val Muted = Color(0xFFA9ACB5)
val Dim = Color(0xFF6B6F7A)
val Warn = Color(0xFFE87A6A)

private val Grotesk = FontFamily(Font(R.font.space_grotesk))

@Composable
fun FoyerTheme(content: @Composable () -> Unit) {
    val base = MaterialTheme.typography
    val typography = base.copy(
        bodyLarge = base.bodyLarge.copy(fontFamily = Grotesk),
        bodyMedium = base.bodyMedium.copy(fontFamily = Grotesk),
        bodySmall = base.bodySmall.copy(fontFamily = Grotesk),
        titleLarge = base.titleLarge.copy(fontFamily = Grotesk),
        titleMedium = base.titleMedium.copy(fontFamily = Grotesk),
        labelLarge = base.labelLarge.copy(fontFamily = Grotesk),
        headlineMedium = base.headlineMedium.copy(fontFamily = Grotesk),
    )
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Amber, onPrimary = Ink, background = Ink, onBackground = Paper,
            surface = PanelC, onSurface = Paper, surfaceVariant = Raised, onSurfaceVariant = Muted,
        ),
        typography = typography,
        content = content,
    )
}

@Composable
fun FoyerApp(vm: Vm, onSignIn: () -> Unit) {
    val ctx = LocalContext.current
    // TVs can crop the picture's edges, so keep the library inside the safe area there.
    val safe = if (remember { isTv(ctx) }) Modifier.padding(horizontal = 48.dp, vertical = 27.dp) else Modifier
    FoyerTheme {
        Surface(Modifier.fillMaxSize().then(safe), color = Ink) {
            when (vm.stage) {
                Stage.SignedOut -> SignInScreen(vm, onSignIn)
                Stage.Ready -> if (vm.showDownloads) DownloadsScreen(vm) else LibraryScreen(vm)
            }
            if (vm.stage == Stage.Ready) DownloadDialogs(vm)
            if (vm.askOsSignIn) OsSignInDialog(vm)
        }
    }
}

@Composable
fun SignInScreen(vm: Vm, onSignIn: () -> Unit) {
    Column(
        Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        androidx.compose.foundation.Image(
            painter = androidx.compose.ui.res.painterResource(R.mipmap.ic_launcher),
            contentDescription = null,
            modifier = Modifier.size(96.dp).clip(RoundedCornerShape(22.dp)),
        )
        Spacer(Modifier.height(14.dp))
        Text("Foyer", fontSize = 40.sp, fontWeight = FontWeight.Bold, fontFamily = Grotesk)
        Text("by Asmit Labs", color = Muted, fontSize = 15.sp)
        Spacer(Modifier.height(26.dp))
        Text(
            "Your Google Drive movies and TV shows, played in full quality, right inside Foyer.",
            color = Paper, fontSize = 15.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
        Spacer(Modifier.height(26.dp))
        if (vm.busy) {
            CircularProgressIndicator(color = Amber)
            Spacer(Modifier.height(8.dp))
            Text("Finish signing in in your browser...", color = Muted, fontSize = 13.sp)
        } else {
            Button(
                onClick = onSignIn,
                colors = ButtonDefaults.buttonColors(containerColor = Amber, contentColor = Ink),
                modifier = Modifier.widthIn(max = 420.dp).fillMaxWidth().height(50.dp).focusRing(),
            ) { Text("Sign in with Google", fontWeight = FontWeight.Bold, fontSize = 16.sp) }
            Spacer(Modifier.height(10.dp))
            Text("Foyer only reads your Drive. It never changes or uploads anything.", color = Dim, fontSize = 12.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        }
        if (vm.error.isNotEmpty()) {
            Spacer(Modifier.height(12.dp))
            Text(vm.error, color = Warn, fontSize = 13.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        }
    }
}

@Composable
fun LibraryScreen(vm: Vm) {
    val ctx = LocalContext.current
    BackHandler(enabled = vm.path.isNotEmpty()) { vm.up() }
    val at_home = vm.path.isEmpty()
    val rows = vm.items.filter { vm.filter.isBlank() || it.name.contains(vm.filter, ignoreCase = true) }
    val videos = rows.filter { it.isVideo }
    val episodeFolder = videos.isNotEmpty() && videos.count { MetaTools.guess(it.name, true).episode } * 2 >= videos.size
    val inShow = vm.path.lastOrNull()?.let { MetaTools.isShowFolder(it.second) } ?: false
    val generic = rows.count { it.isDir && MetaTools.isGeneric(it.name) }
    val grid = vm.posters && vm.hasTmdb && !at_home && !episodeFolder && !inShow && generic * 2 < maxOf(rows.size, 1)
    val shown = if (grid) rows.filter { it.isDir || it.isVideo } else rows
    // Tablets and TVs: bigger posters, and the list in columns instead of one stretched row.
    val wide = LocalConfiguration.current.screenWidthDp >= 840

    LaunchedEffect(rows, grid) {
        if (grid) rows.filter { it.isDir || it.isVideo }.forEach { vm.want(it) }
    }

    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        // Top bar
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (!at_home) {
                TextButton(modifier = Modifier.focusRing(), onClick = { vm.up() }) { Text("Back", color = Amber) }
            }
            Column(Modifier.weight(1f).padding(horizontal = 4.dp)) {
                Text(
                    if (at_home) "Foyer" else vm.path.last().second,
                    fontSize = 18.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                if (at_home && Auth.email.isNotEmpty()) Text(Auth.email, color = Muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (vm.loading) CircularProgressIndicator(Modifier.size(20.dp), color = Amber, strokeWidth = 2.dp)
            TextButton(modifier = Modifier.focusRing(), onClick = { vm.load() }) { Text("Refresh", color = Muted) }
            val active = Downloads.list.count { it.owner == Auth.email && it.status.pending }
            TextButton(modifier = Modifier.focusRing(), onClick = { vm.showDownloads = true }) { Text(if (active > 0) "Downloads ($active)" else "Downloads", color = if (active > 0) Amber else Muted) }
            Menu(vm)
        }

        if (!at_home) {
            OutlinedTextField(
                value = vm.filter, onValueChange = { vm.filter = it }, singleLine = true,
                placeholder = { Text("Filter...", color = Dim) },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
            )
            Spacer(Modifier.height(6.dp))
        }
        if (vm.loadError.isNotEmpty()) Text(vm.loadError, color = Warn, modifier = Modifier.padding(12.dp), fontSize = 13.sp)

        Box(Modifier.weight(1f)) {
            if (grid) {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(if (wide) 150.dp else 118.dp),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    items(shown, key = { it.id }) { it -> Card(vm, it) }
                }
            } else {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(minSize = 360.dp),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(vertical = 4.dp),
                ) {
                    if (at_home) items(vm.continueWatching, key = { "cw:" + it.id }) { r -> ContinueRow(vm, r) }
                    items(shown, key = { it.id }) { it -> ListRow(vm, it, at_home) }
                }
            }
            if (shown.isEmpty() && !vm.loading && vm.loadError.isEmpty() && !(at_home && vm.continueWatching.isNotEmpty())) {
                Text(
                    if (at_home) "Nothing here yet. Long-press a folder and choose \"Use as a library\", or ask a friend to share a folder with your Google account." else "(empty)",
                    color = Muted, modifier = Modifier.padding(20.dp), fontSize = 14.sp,
                )
            }
        }

        if (vm.note.isNotEmpty()) Text(vm.note, color = Muted, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 12.dp, vertical = 2.dp))
        if (vm.hasTmdb && vm.posters && grid) {
            Text(
                "This product uses the TMDB API but is not endorsed or certified by TMDB.",
                color = Dim, fontSize = 10.sp,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp).combinedClickable(onClick = {
                    ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://www.themoviedb.org")))
                }),
            )
        }
    }
}

@Composable
private fun Menu(vm: Vm) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton(modifier = Modifier.focusRing(), onClick = { open = true }) { Text("More", color = Muted) }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            if (vm.hasTmdb) {
                DropdownMenuItem(
                    text = { Text(if (vm.posters) "Turn posters off" else "Turn posters on") },
                    onClick = { vm.showPosters(!vm.posters); open = false },
                )
            }
            DropdownMenuItem(
                text = { Text(if (vm.builtIn) "Open videos in another app" else "Use Foyer's built-in player") },
                onClick = { vm.useBuiltIn(!vm.builtIn); open = false },
            )
            if (vm.builtIn) {
                DropdownMenuItem(
                    text = { Text(if (vm.pip) "Turn picture-in-picture off" else "Turn picture-in-picture on") },
                    onClick = { vm.usePip(!vm.pip); open = false },
                )
                DropdownMenuItem(
                    text = { Text(if (vm.backgroundPlay) "Turn background play off" else "Turn background play on") },
                    onClick = { vm.useBackgroundPlay(!vm.backgroundPlay); open = false },
                )
            }
            if (OpenSubtitles.available) {
                DropdownMenuItem(
                    text = { Text(if (vm.osUser.isEmpty()) "Sign in to OpenSubtitles" else "Sign out of OpenSubtitles (${vm.osUser})") },
                    onClick = { open = false; if (vm.osUser.isEmpty()) vm.askOsSignIn = true else vm.osSignOut() },
                )
            }
            DropdownMenuItem(text = { Text("Sign out") }, onClick = {
                open = false
                if (Downloads.mine().isNotEmpty()) vm.askSignOut = true else vm.signOut()
            })
        }
    }
}

@Composable
private fun ItemMenu(vm: Vm, it: Item, expanded: Boolean, onDismiss: () -> Unit) {
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        if (it.isDir) {
            DropdownMenuItem(text = { Text("Open") }, onClick = { onDismiss(); vm.open(it) })
            if (it.id != "root") {
                if (vm.libraries.any { l -> l.first == it.id }) {
                    DropdownMenuItem(text = { Text("Remove from my libraries") }, onClick = { onDismiss(); vm.removeLibrary(it) })
                } else {
                    DropdownMenuItem(text = { Text("Use as a library") }, onClick = { onDismiss(); vm.addLibrary(it) })
                }
                DropdownMenuItem(text = { Text("Download videos in this folder") }, onClick = { onDismiss(); vm.askDownloadFolder(it) })
            }
        } else if (it.isVideo) {
            DropdownMenuItem(text = { Text(if (vm.builtIn) "Play" else "Play in another app") }, onClick = { onDismiss(); vm.play(it) })
            DropdownMenuItem(
                text = { Text(if (vm.builtIn) "Play in another app" else "Play in Foyer") },
                onClick = { onDismiss(); if (vm.builtIn) vm.playExternal(it) else vm.playBuiltIn(it) },
            )
            val d = Downloads.list.firstOrNull { x -> x.id == it.id && x.owner == Auth.email }
            when {
                d == null || d.status == DlStatus.Failed -> DropdownMenuItem(
                    text = { Text(if (it.size > 0) "Download (${humanBytes(it.size)})" else "Download") },
                    onClick = { onDismiss(); vm.askDownload(it) },
                )
                d.status == DlStatus.Done -> DropdownMenuItem(text = { Text("Delete download") }, onClick = { onDismiss(); vm.deleteAsk = listOf(d) })
                else -> DropdownMenuItem(text = { Text("${d.status.label}: see Downloads") }, onClick = { onDismiss(); vm.showDownloads = true })
            }
        }
    }
}

@Composable
private fun Card(vm: Vm, it: Item) {
    var menu by remember { mutableStateOf(false) }
    val g = MetaTools.guess(it.name, !it.isDir)
    val meta = vm.metas[MetaTools.key(g)]
    val title = meta?.let { m -> if (m.year.isNotEmpty()) "${m.title} (${m.year})" else m.title } ?: g.title.ifEmpty { it.name }
    Column(
        Modifier.focusRing(RoundedCornerShape(10.dp)).menuKey { menu = true }.clip(RoundedCornerShape(10.dp)).background(Raised)
            .combinedClickable(onClick = { if (it.isDir) vm.open(it) else vm.play(it) }, onLongClick = { menu = true }),
    ) {
        Box(Modifier.fillMaxWidth().aspectRatio(2f / 3f), contentAlignment = Alignment.Center) {
            if (meta != null && meta.poster.isNotEmpty()) {
                AsyncImage(model = meta.poster, contentDescription = title, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
            } else {
                Text(if (it.isDir) "\uD83D\uDCC1" else "\u25B6", fontSize = 34.sp, color = Amber)
            }
        }
        Text(title, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(8.dp))
        ItemMenu(vm, it, menu) { menu = false }
    }
}

@Composable
private fun ListRow(vm: Vm, it: Item, atHome: Boolean) {
    var menu by remember { mutableStateOf(false) }
    Box {
        androidx.compose.foundation.layout.Row(
            Modifier.fillMaxWidth().focusRing().menuKey { menu = true }
                .combinedClickable(onClick = { if (it.isDir) vm.open(it) else if (it.isVideo) vm.play(it) }, onLongClick = { menu = true })
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(if (it.isDir) "\uD83D\uDCC1" else if (it.isVideo) "\u25B6" else "\u2022", color = if (it.isDir || it.isVideo) Amber else Dim, modifier = Modifier.padding(end = 12.dp))
            Column(Modifier.weight(1f)) {
                Text(it.name, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                val saved = !it.isDir && Downloads.list.any { d -> d.id == it.id && d.owner == Auth.email && d.status == DlStatus.Done }
                val sub = if (atHome) it.section else if (it.isDir) "" else listOf(humanSize(it.size), if (saved) "Downloaded" else "").filter { s -> s.isNotEmpty() }.joinToString(" \u00B7 ")
                if (sub.isNotEmpty()) Text(sub, color = Muted, fontSize = 12.sp)
            }
        }
        ItemMenu(vm, it, menu) { menu = false }
    }
}

@Composable
private fun ContinueRow(vm: Vm, r: Resume) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.fillMaxWidth().focusRing().menuKey { menu = true }
                .combinedClickable(onClick = { vm.playResume(r) }, onLongClick = { menu = true })
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("\u25B6", color = Amber, modifier = Modifier.padding(end = 12.dp))
            Column(Modifier.weight(1f)) {
                Text(r.name, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text("Continue watching \u00B7 ${timeLeftLabel(r.pos, r.duration)}", color = Amber, fontSize = 12.sp)
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(text = { Text("Resume") }, onClick = { menu = false; vm.playResume(r) })
            DropdownMenuItem(text = { Text("Remove from Continue watching") }, onClick = { menu = false; vm.forget(r) })
        }
    }
}

/** The remote's Menu key opens an item's menu, for remotes that can't long-press. */
private fun Modifier.menuKey(open: () -> Unit): Modifier = onPreviewKeyEvent { e ->
    if (e.key == Key.Menu && e.type == KeyEventType.KeyUp) {
        open()
        true
    } else {
        false
    }
}

/** Your own OpenSubtitles account. Only the session token it returns is kept on the phone. */
@Composable
private fun OsSignInDialog(vm: Vm) {
    var user by remember { mutableStateOf("") }
    var pass by remember { mutableStateOf("") }
    androidx.compose.material3.AlertDialog(
        onDismissRequest = { if (!vm.osBusy) vm.askOsSignIn = false },
        title = { Text("Sign in to OpenSubtitles") },
        text = {
            Column {
                Text("Signing in raises how many subtitles you can download a day. Foyer keeps only the session, not your password.", color = Muted, fontSize = 13.sp)
                Spacer(Modifier.height(10.dp))
                OutlinedTextField(value = user, onValueChange = { user = it }, singleLine = true, label = { Text("Username") })
                Spacer(Modifier.height(6.dp))
                OutlinedTextField(
                    value = pass, onValueChange = { pass = it }, singleLine = true, label = { Text("Password") },
                    visualTransformation = androidx.compose.ui.text.input.PasswordVisualTransformation(),
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = androidx.compose.ui.text.input.KeyboardType.Password),
                )
                if (vm.osError.isNotEmpty()) Text(vm.osError, color = Warn, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
            }
        },
        confirmButton = {
            TextButton(onClick = { vm.osSignIn(user, pass) }, enabled = !vm.osBusy && user.isNotBlank() && pass.isNotEmpty(), modifier = Modifier.focusRing()) {
                Text(if (vm.osBusy) "Signing in..." else "Sign in", color = Amber)
            }
        },
        dismissButton = { TextButton(onClick = { vm.askOsSignIn = false }, enabled = !vm.osBusy, modifier = Modifier.focusRing()) { Text("Cancel", color = Muted) } },
    )
}

private fun humanSize(b: Long): String = humanBytes(b)
