package com.asmitlabs.foyer

/** Pure HDR decision logic (no Android classes) so it can be unit tested. */

/** What the screen can show. Filled from Display.HdrCapabilities on Android. */
data class DisplayHdr(val hdr10: Boolean, val hlg: Boolean, val dolbyVision: Boolean, val hdr10Plus: Boolean = false) {
    val any: Boolean get() = hdr10 || hlg || dolbyVision || hdr10Plus
    /** HDR10 / PQ capable (Dolby Vision and HDR10+ screens always take an HDR10 base signal). */
    val pq: Boolean get() = hdr10 || hdr10Plus || dolbyVision

    companion object {
        val NONE = DisplayHdr(false, false, false)
    }
}

enum class VideoDynamicRange { Sdr, Pq, Hlg }

/** From mpv `video-params/gamma` (and primaries). Anything unknown counts as SDR. */
fun classifyVideo(primaries: String?, gamma: String?): VideoDynamicRange = when (gamma?.trim()?.lowercase()) {
    "pq" -> VideoDynamicRange.Pq
    "hlg" -> VideoDynamicRange.Hlg
    else -> VideoDynamicRange.Sdr
}

enum class HdrMode { Sdr, Passthrough, ToneMap }

data class HdrDecision(val mode: HdrMode, val options: Map<String, String>)

private val BASE = mapOf("hdr-compute-peak" to "auto")

/**
 * Display capability + video type -> mode and mpv options.
 * - SDR video: nothing special.
 * - HDR video on a screen that can show that transfer: passthrough (signal BT.2020 + PQ/HLG to the display).
 * - Otherwise: tone-map to SDR BT.709 so it never looks washed out.
 */
fun decideHdr(display: DisplayHdr, video: VideoDynamicRange): HdrDecision = when (video) {
    VideoDynamicRange.Sdr -> HdrDecision(
        HdrMode.Sdr,
        mapOf("target-colorspace-hint" to "no", "target-trc" to "auto", "target-prim" to "auto"),
    )
    VideoDynamicRange.Pq, VideoDynamicRange.Hlg -> {
        val ok = if (video == VideoDynamicRange.Pq) display.pq else display.hlg || display.pq
        if (ok) {
            val trc = if (video == VideoDynamicRange.Pq) "pq" else "hlg"
            HdrDecision(
                HdrMode.Passthrough,
                BASE + mapOf("target-colorspace-hint" to "yes", "target-trc" to trc, "target-prim" to "bt.2020"),
            )
        } else {
            HdrDecision(
                HdrMode.ToneMap,
                BASE + mapOf(
                    "target-colorspace-hint" to "no", "target-trc" to "srgb", "target-prim" to "bt.709",
                    "tone-mapping" to "bt.2390",
                ),
            )
        }
    }
}

/** Options to set before playback: tone mapping defaults are safe for every file. */
fun baseHdrOptions(display: DisplayHdr): Map<String, String> =
    BASE + mapOf("tone-mapping" to "bt.2390") + if (display.any) mapOf("vo" to "gpu-next") else emptyMap()
