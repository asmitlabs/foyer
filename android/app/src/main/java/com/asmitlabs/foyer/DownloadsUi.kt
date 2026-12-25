package com.asmitlabs.foyer

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Everything saved on the phone, how much room it takes, and what is left. */
@Composable
fun DownloadsScreen(vm: Vm) {
    BackHandler { vm.showDownloads = false }
    val all = Downloads.list
    val mine = all.filter { it.owner == Auth.email }.sortedByDescending { it.added }
    val used = remember(all) { Downloads.usedBytes() }
    val disk = remember(all) { Downloads.disk() }
    val free = disk.first
    val watched = mine.filter { it.watched && it.status == DlStatus.Done && !Downloads.missing(it) }

    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(modifier = Modifier.focusRing(), onClick = { vm.showDownloads = false }) { Text("Back", color = Amber) }
            Text("Downloads", fontSize = 18.sp, fontWeight = FontWeight.Bold, modifier = Modifier.weight(1f).padding(horizontal = 4.dp))
        }

        // Storage, up front: what Foyer uses, what is free, and what it always leaves alone.
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp)) {
            Text("Foyer's downloads use ${humanBytes(used).ifEmpty { "0 B" }}", fontSize = 15.sp, fontWeight = FontWeight.Bold)
            Text("${humanBytes(free)} free on this phone", color = Muted, fontSize = 13.sp)
            Spacer(Modifier.height(6.dp))
            val share = if (used + free > 0) used.toFloat() / (used + free) else 0f
            LinearProgressIndicator(progress = { share }, modifier = Modifier.fillMaxWidth(), color = Amber, trackColor = Raised)
            Spacer(Modifier.height(4.dp))
            Text("Foyer always leaves ${humanBytes(storageReserve(disk.second))} free for the phone and stops downloading below that.", color = Dim, fontSize = 11.sp)
        }

        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Download over Wi-Fi only", fontSize = 14.sp, modifier = Modifier.weight(1f))
            Switch(
                modifier = Modifier.focusRing(RoundedCornerShape(16.dp)),
                checked = vm.wifiOnly, onCheckedChange = { vm.useWifiOnly(it) },
                colors = SwitchDefaults.colors(checkedThumbColor = Ink, checkedTrackColor = Amber),
            )
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("After watching", fontSize = 14.sp, modifier = Modifier.weight(1f))
            AfterWatch.entries.forEach { a ->
                TextButton(modifier = Modifier.focusRing(), onClick = { vm.useAfterWatch(a) }) {
                    Text(a.label, color = if (vm.afterWatch == a) Amber else Muted, fontWeight = if (vm.afterWatch == a) FontWeight.Bold else FontWeight.Normal)
                }
            }
        }
        if (watched.isNotEmpty()) {
            TextButton(onClick = { vm.deleteAsk = watched }, modifier = Modifier.padding(horizontal = 8.dp).focusRing()) {
                Text("Delete ${watched.size} watched (${humanBytes(watched.sumOf { it.size })})", color = Amber)
            }
        }

        if (mine.isEmpty()) {
            Text(
                "Nothing downloaded yet. Long-press a video, or a season's folder, in your library and choose Download.",
                color = Muted, fontSize = 14.sp, modifier = Modifier.padding(20.dp),
            )
        }
        LazyColumn(Modifier.weight(1f)) {
            items(mine, key = { it.id }) { d -> DownloadRow(vm, d) }
        }
    }
}

@Composable
private fun DownloadRow(vm: Vm, d: Dl) {
    val ctx = LocalContext.current
    val missing = Downloads.missing(d)
    val playable = d.status == DlStatus.Done && !missing
    Column(
        Modifier.fillMaxWidth().focusRing().clickable(enabled = playable) { vm.playDownload(d) }.padding(horizontal = 16.dp, vertical = 10.dp),
    ) {
        Text(d.name, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        val pct = progressPercent(d.bytes, d.size)
        val line = when {
            missing -> "Missing from the phone (deleted outside Foyer?)"
            d.status == DlStatus.Done -> listOf(humanBytes(d.size), if (d.watched) "Watched" else "").filter { it.isNotEmpty() }.joinToString(" \u00B7 ")
            d.size > 0 -> "${d.status.label} \u00B7 ${humanBytes(d.bytes).ifEmpty { "0 B" }} of ${humanBytes(d.size)} ($pct%)"
            else -> "${d.status.label} \u00B7 ${humanBytes(d.bytes).ifEmpty { "0 B" }}"
        }
        val bad = missing || d.status == DlStatus.Failed || d.status == DlStatus.StorageFull
        Text(line, color = if (bad) Warn else Muted, fontSize = 12.sp)
        if (d.error.isNotEmpty() && (d.status == DlStatus.Failed || d.status == DlStatus.StorageFull)) Text(d.error, color = Warn, fontSize = 12.sp)
        if (d.status != DlStatus.Done && d.size > 0) {
            Spacer(Modifier.height(4.dp))
            LinearProgressIndicator(progress = { pct / 100f }, modifier = Modifier.fillMaxWidth(), color = Amber, trackColor = Raised)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            when {
                missing -> TextButton(modifier = Modifier.focusRing(), onClick = {
                    Downloads.delete(d.id)
                    vm.askDownload(Item(d.id, d.name, "video/*", d.size, ""), d.folder)
                }) { Text("Download again", color = Amber) }
                d.status == DlStatus.Done -> {
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.playDownload(d) }) { Text("Play", color = Amber) }
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.deleteAsk = listOf(d) }) { Text("Delete", color = Muted) }
                }
                d.status.pending -> {
                    TextButton(modifier = Modifier.focusRing(), onClick = { Downloads.pause(d.id) }) { Text("Pause", color = Amber) }
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.deleteAsk = listOf(d) }) { Text("Cancel", color = Muted) }
                }
                else -> {
                    TextButton(modifier = Modifier.focusRing(), onClick = { Downloads.resume(ctx, d.id) }) { Text(if (d.status == DlStatus.Failed) "Retry" else "Resume", color = Amber) }
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.deleteAsk = listOf(d) }) { Text("Cancel", color = Muted) }
                }
            }
        }
    }
}

/** The dialogs about downloads, shown over whichever screen is open. */
@Composable
fun DownloadDialogs(vm: Vm) {
    vm.plan?.let { p -> PlanDialog(vm, p) }

    if (vm.deleteAsk.isNotEmpty()) {
        val list = vm.deleteAsk
        val done = list.filter { it.status == DlStatus.Done }
        val bytes = done.sumOf { maxOf(it.size, 0L) } + list.filter { it.status != DlStatus.Done }.sumOf { it.bytes }
        val title = when {
            list.size > 1 -> "Delete ${list.size} downloads?"
            done.isEmpty() -> "Cancel this download?"
            else -> "Delete this download?"
        }
        AlertDialog(
            onDismissRequest = { vm.deleteAsk = emptyList() },
            title = { Text(title) },
            text = {
                Text(
                    (if (list.size == 1) list[0].name + "\n\n" else "") +
                        "Frees ${humanBytes(bytes).ifEmpty { "0 B" }} on this phone. It stays in your Drive, so you can download it again.",
                )
            },
            confirmButton = { TextButton(modifier = Modifier.focusRing(), onClick = { vm.confirmDelete() }) { Text(if (done.isEmpty()) "Cancel download" else "Delete", color = Warn) } },
            dismissButton = { TextButton(modifier = Modifier.focusRing(), onClick = { vm.deleteAsk = emptyList() }) { Text("Keep", color = Muted) } },
        )
    }

    if (vm.askSignOut) {
        val mine = Downloads.mine()
        val bytes = mine.sumOf { if (it.status == DlStatus.Done) maxOf(it.size, 0L) else it.bytes }
        AlertDialog(
            onDismissRequest = { vm.askSignOut = false },
            title = { Text("Sign out") },
            text = {
                Text(
                    "This account has ${mine.size} download${if (mine.size == 1) "" else "s"} on the phone (${humanBytes(bytes).ifEmpty { "0 B" }}). " +
                        "Kept downloads only show again when this account signs back in.",
                )
            },
            confirmButton = {
                Column(horizontalAlignment = Alignment.End) {
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.signOut(deleteDownloads = true) }) { Text("Delete downloads and sign out", color = Warn) }
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.signOut(deleteDownloads = false) }) { Text("Keep downloads and sign out", color = Amber) }
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.askSignOut = false }) { Text("Cancel", color = Muted) }
                }
            },
        )
    }
}

@Composable
private fun PlanDialog(vm: Vm, p: DlPlan) {
    val dismiss = { vm.plan = null }
    if (p.items.isEmpty()) {
        AlertDialog(
            onDismissRequest = dismiss,
            title = { Text("Nothing new to download") },
            text = { Text(if (p.skipped > 0) "The ${p.skipped} video${if (p.skipped == 1) " here is" else "s here are"} already downloaded or downloading." else "There are no videos directly in this folder.") },
            confirmButton = { TextButton(modifier = Modifier.focusRing(), onClick = dismiss) { Text("OK", color = Amber) } },
        )
        return
    }
    val one = p.items.size == 1
    val sizeText = buildString {
        append(humanBytes(p.bytes).ifEmpty { "0 B" })
        if (p.unknownSize > 0) append(if (p.unknownSize == p.items.size) " (Drive didn't say how big)" else ", plus ${p.unknownSize} of unknown size")
    }
    val extra = buildString {
        if (p.skipped > 0) append("\n${p.skipped} already downloaded or downloading are skipped.")
        append(if (vm.wifiOnly) "\nDownloads wait for Wi-Fi." else "\nDownloads can use mobile data.")
    }
    if (p.fits) {
        AlertDialog(
            onDismissRequest = dismiss,
            title = { Text(if (one) "Download this video?" else "Download ${p.items.size} videos?") },
            text = {
                Text(
                    (if (one) p.items[0].name else vm.planTitle) + "\n\n" +
                        "Size: $sizeText\n" +
                        "Free on this phone: ${humanBytes(p.free)}, about ${humanBytes(maxOf(p.free - p.bytes, 0L)).ifEmpty { "0 B" }} after." + extra,
                )
            },
            confirmButton = { TextButton(modifier = Modifier.focusRing(), onClick = { vm.confirmDownload(p.items) }) { Text("Download", color = Amber) } },
            dismissButton = { TextButton(modifier = Modifier.focusRing(), onClick = dismiss) { Text("Cancel", color = Muted) } },
        )
    } else {
        val some = p.firstThatFit()
        AlertDialog(
            onDismissRequest = dismiss,
            title = { Text("Not enough space") },
            text = {
                Text(
                    "This needs $sizeText, but only ${humanBytes(maxOf(p.room, 0L)).ifEmpty { "0 B" }} can be used for downloads right now " +
                        "(${humanBytes(p.free)} free, minus what the phone needs and what is already waiting to download).\n\n" +
                        "Free up space, or delete watched downloads." +
                        if (some.isNotEmpty()) "\n\nThe first ${some.size} would fit (${humanBytes(some.sumOf { maxOf(it.size, 0L) })})." else "",
                )
            },
            confirmButton = {
                if (some.isNotEmpty()) {
                    TextButton(modifier = Modifier.focusRing(), onClick = { vm.confirmDownload(some) }) { Text("Download the first ${some.size}", color = Amber) }
                } else {
                    TextButton(modifier = Modifier.focusRing(), onClick = dismiss) { Text("OK", color = Amber) }
                }
            },
            dismissButton = { if (some.isNotEmpty()) TextButton(modifier = Modifier.focusRing(), onClick = dismiss) { Text("Cancel", color = Muted) } },
        )
    }
}
