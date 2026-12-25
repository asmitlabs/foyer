package com.asmitlabs.foyer

import java.util.Locale

/** Plain Kotlin labels for the player's Info panel and HDR badge. No Android classes, so they can be unit tested. */

enum class HdrKind(val label: String) { Sdr("SDR"), Hdr10("HDR10"), Hlg("HLG"), DolbyVision("Dolby Vision") }

/**
 * The video's dynamic range from mpv's `video-params/gamma` and the track's `dolby-vision-profile`
 * (empty or null when mpv reports none). HDR10+ isn't reported by mpv, so it shows as HDR10.
 */
fun hdrKind(gamma: String?, doviProfile: String?): HdrKind = when {
    !doviProfile.isNullOrBlank() && doviProfile != "0" -> HdrKind.DolbyVision
    classifyVideo(null, gamma) == VideoDynamicRange.Pq -> HdrKind.Hdr10
    classifyVideo(null, gamma) == VideoDynamicRange.Hlg -> HdrKind.Hlg
    else -> HdrKind.Sdr
}

fun hdrLabel(kind: HdrKind, doviProfile: String?): String = when {
    kind != HdrKind.DolbyVision -> kind.label
    doviProfile == "5" -> "Dolby Vision profile 5 (colours may be off: no HDR10 base layer)"
    else -> "Dolby Vision profile $doviProfile"
}

/** "3840 x 2160 (4K)". Empty when unknown. */
fun resolutionLabel(w: Int?, h: Int?): String {
    if (w == null || h == null || w <= 0 || h <= 0) return ""
    val tag = when {
        w >= 3800 || h >= 2100 -> "4K"
        w >= 2500 || h >= 1400 -> "1440p"
        w >= 1900 || h >= 1000 -> "1080p"
        w >= 1200 || h >= 700 -> "720p"
        else -> "SD"
    }
    return "$w \u00D7 $h ($tag)"
}

/** Bits per colour channel from an mpv pixel format such as yuv420p10, p010 or nv12. Null when it can't tell. */
fun bitDepth(pixfmt: String?): Int? {
    val f = pixfmt?.lowercase()?.trim().orEmpty()
    if (f.isEmpty()) return null
    if (f == "p010" || f.contains("p10") || f.endsWith("10le") || f.endsWith("10be") || f == "y210") return 10
    if (f == "p012" || f.contains("p12")) return 12
    if (f == "p016" || f.contains("p16")) return 16
    if (f == "nv12" || f == "nv21" || f.startsWith("yuv") || f.startsWith("yuvj") || f.startsWith("rgb") || f.startsWith("bgr")) return 8
    return null
}

/** 23.976 -> "23.976 fps", 25.0 -> "25 fps". Empty when unknown. */
fun fpsLabel(fps: Double?): String {
    if (fps == null || fps.isNaN() || fps <= 0) return ""
    val s = String.format(Locale.US, "%.3f", fps).trimEnd('0').trimEnd('.')
    return "$s fps"
}

fun screenLabel(d: DisplayHdr): String {
    val types = listOfNotNull(
        "HDR10".takeIf { d.hdr10 }, "HDR10+".takeIf { d.hdr10Plus }, "HLG".takeIf { d.hlg }, "Dolby Vision".takeIf { d.dolbyVision },
    )
    return if (types.isEmpty()) "SDR screen" else "HDR screen (${types.joinToString(", ")})"
}

fun outputLabel(mode: HdrMode): String = when (mode) {
    HdrMode.Sdr -> "SDR"
    HdrMode.Passthrough -> "HDR, sent to the screen as HDR"
    HdrMode.ToneMap -> "Tone-mapped to SDR (this screen can't show this HDR type)"
}
