//! What the player's Info panel and HDR badge show, built from mpv properties. Shared by the SDR and HDR players.
//! Pure functions, unit tested; the players pass a property getter.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HdrKind {
    Sdr,
    Hdr10,
    Hlg,
    DolbyVision,
}

impl HdrKind {
    pub fn label(self) -> &'static str {
        match self {
            HdrKind::Sdr => "SDR",
            HdrKind::Hdr10 => "HDR10",
            HdrKind::Hlg => "HLG",
            HdrKind::DolbyVision => "Dolby Vision",
        }
    }
}

/// The video's dynamic range from mpv's `video-params/gamma` and the track's `dolby-vision-profile` (empty when mpv
/// reports none). mpv does not report HDR10+, so it shows as HDR10.
pub fn hdr_kind(gamma: &str, dovi_profile: &str) -> HdrKind {
    let d = dovi_profile.trim();
    if !d.is_empty() && d != "0" {
        return HdrKind::DolbyVision;
    }
    match gamma.trim().to_lowercase().as_str() {
        "pq" | "st2084" => HdrKind::Hdr10,
        "hlg" | "arib-std-b67" => HdrKind::Hlg,
        _ => HdrKind::Sdr,
    }
}

pub fn hdr_label(kind: HdrKind, dovi_profile: &str) -> String {
    match (kind, dovi_profile.trim()) {
        (HdrKind::DolbyVision, "5") => "Dolby Vision profile 5 (colours may be off: no HDR10 base layer)".into(),
        (HdrKind::DolbyVision, p) => format!("Dolby Vision profile {}", p),
        (k, _) => k.label().into(),
    }
}

/// "3840 x 2160 (4K)". Empty when unknown.
pub fn resolution_label(w: i64, h: i64) -> String {
    if w <= 0 || h <= 0 {
        return String::new();
    }
    let tag = if w >= 3800 || h >= 2100 {
        "4K"
    } else if w >= 2500 || h >= 1400 {
        "1440p"
    } else if w >= 1900 || h >= 1000 {
        "1080p"
    } else if w >= 1200 || h >= 700 {
        "720p"
    } else {
        "SD"
    };
    format!("{} x {} ({})", w, h, tag)
}

/// Bits per colour channel from an mpv pixel format such as yuv420p10, p010 or nv12. None when it can't tell.
pub fn bit_depth(pixfmt: &str) -> Option<u32> {
    let f = pixfmt.trim().to_lowercase();
    if f.is_empty() {
        return None;
    }
    if f == "p010" || f.contains("p10") || f.ends_with("10le") || f.ends_with("10be") || f == "y210" {
        return Some(10);
    }
    if f == "p012" || f.contains("p12") {
        return Some(12);
    }
    if f == "p016" || f.contains("p16") {
        return Some(16);
    }
    if f == "nv12" || f == "nv21" || f.starts_with("yuv") || f.starts_with("rgb") || f.starts_with("bgr") {
        return Some(8);
    }
    None
}

/// 23.976 -> "23.976 fps", 25.0 -> "25 fps". Empty when unknown.
pub fn fps_label(fps: f64) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        return String::new();
    }
    let s = format!("{:.3}", fps);
    format!("{} fps", s.trim_end_matches('0').trim_end_matches('.'))
}

pub fn codec_name(codec: &str) -> String {
    let c = codec.trim().to_lowercase();
    match c.as_str() {
        "" => String::new(),
        "hevc" | "h265" => "HEVC (H.265)".into(),
        "h264" | "avc" => "H.264".into(),
        "av1" => "AV1".into(),
        "vp9" => "VP9".into(),
        "mpeg2video" => "MPEG-2".into(),
        "eac3" => "E-AC-3".into(),
        "ac3" => "AC-3".into(),
        "truehd" => "TrueHD".into(),
        "dts" => "DTS".into(),
        "aac" => "AAC".into(),
        "opus" => "Opus".into(),
        "flac" => "FLAC".into(),
        "subrip" => "SRT".into(),
        "ass" | "ssa" => "ASS".into(),
        "hdmv_pgs_subtitle" => "PGS".into(),
        _ => c.to_uppercase(),
    }
}

pub fn channel_label(n: i64) -> String {
    match n {
        i if i <= 0 => String::new(),
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{}ch", n),
    }
}

/// What reaches the screen. `hdr_player` is false for the SDR (OpenGL) player, which always tone-maps.
pub fn output_label(source: HdrKind, hdr_player: bool, target_gamma: &str, display_hdr: bool) -> String {
    let t = target_gamma.trim().to_lowercase();
    if hdr_player && matches!(t.as_str(), "pq" | "hlg" | "st2084" | "arib-std-b67") {
        return "HDR, sent to the screen as HDR".into();
    }
    if source == HdrKind::Sdr {
        return "SDR".into();
    }
    if !hdr_player {
        "Tone-mapped to SDR (SDR player)".into()
    } else if !display_hdr {
        "Tone-mapped to SDR (Windows HDR is off)".into()
    } else {
        "Tone-mapped to SDR".into()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// (label, value) rows for the Info panel.
    pub rows: Vec<(String, String)>,
    /// "HDR10", "HLG", "Dolby Vision", or empty for SDR videos.
    pub badge: String,
}

impl Info {
    /// "Label: value" lines, the form the HDR player's script reads.
    pub fn text(&self) -> String {
        self.rows.iter().map(|(k, v)| format!("{}: {}", k, v)).collect::<Vec<_>>().join("\n")
    }
}

/// Builds the Info panel from mpv properties (`get` returns a property as a string, None when unavailable).
pub fn gather(get: &dyn Fn(&str) -> Option<String>, hdr_player: bool, display_hdr: bool) -> Info {
    let g = |k: &str| get(k).unwrap_or_default();
    let num = |k: &str| g(k).trim().parse::<f64>().ok();
    let mut rows: Vec<(String, String)> = vec![];
    let mut add = |k: &str, v: String| {
        if !v.trim().is_empty() {
            rows.push((k.to_string(), v));
        }
    };
    let res = resolution_label(num("video-params/w").unwrap_or(0.0) as i64, num("video-params/h").unwrap_or(0.0) as i64);
    add("Resolution", res);
    add("Video", codec_name(&g("current-tracks/video/codec")));
    let dovi = g("current-tracks/video/dolby-vision-profile");
    let kind = hdr_kind(&g("video-params/gamma"), &dovi);
    add("Dynamic range", hdr_label(kind, &dovi));
    add("Frame rate", fps_label(num("container-fps").or_else(|| num("estimated-vf-fps")).unwrap_or(0.0)));
    let pix = get("video-params/hw-pixelformat").filter(|p| !p.is_empty()).unwrap_or_else(|| g("video-params/pixelformat"));
    add("Bit depth", bit_depth(&pix).map(|b| format!("{}-bit", b)).unwrap_or_default());
    let hw = g("hwdec-current");
    add("Decoding", if hw.is_empty() || hw == "no" { String::new() } else { format!("hardware ({})", hw) });
    let audio = {
        let lang = crate::player::lang_name(&g("current-tracks/audio/lang"));
        let ch = channel_label(num("audio-params/channel-count").or_else(|| num("current-tracks/audio/demux-channel-count")).unwrap_or(0.0) as i64);
        let parts: Vec<String> = [lang, [codec_name(&g("current-tracks/audio/codec")), ch].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" ")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        parts.join(", ")
    };
    add("Audio", audio);
    let sub = if g("current-tracks/sub/id").is_empty() {
        "Off".to_string()
    } else {
        let lang = crate::player::lang_name(&g("current-tracks/sub/lang"));
        let codec = codec_name(&g("current-tracks/sub/codec"));
        [lang, codec].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    };
    add("Subtitles", if sub.is_empty() { "On".into() } else { sub });
    add("Screen", if display_hdr { "HDR is on in Windows".into() } else { "SDR (Windows HDR is off)".into() });
    add("Output", output_label(kind, hdr_player, &g("video-target-params/gamma"), display_hdr));
    Info { rows, badge: if kind == HdrKind::Sdr { String::new() } else { kind.label().to_string() } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn dynamic_range() {
        assert_eq!(hdr_kind("pq", ""), HdrKind::Hdr10);
        assert_eq!(hdr_kind("hlg", ""), HdrKind::Hlg);
        assert_eq!(hdr_kind("bt.1886", ""), HdrKind::Sdr);
        assert_eq!(hdr_kind("pq", "8"), HdrKind::DolbyVision);
        assert_eq!(hdr_kind("pq", "0"), HdrKind::Hdr10);
        assert_eq!(hdr_label(HdrKind::DolbyVision, "8"), "Dolby Vision profile 8");
        assert!(hdr_label(HdrKind::DolbyVision, "5").contains("no HDR10 base layer"));
    }

    #[test]
    fn labels() {
        assert_eq!(resolution_label(3840, 2160), "3840 x 2160 (4K)");
        assert_eq!(resolution_label(1920, 800), "1920 x 800 (1080p)");
        assert_eq!(resolution_label(0, 0), "");
        assert_eq!(bit_depth("p010"), Some(10));
        assert_eq!(bit_depth("yuv420p10"), Some(10));
        assert_eq!(bit_depth("nv12"), Some(8));
        assert_eq!(bit_depth("d3d11"), None);
        assert_eq!(fps_label(23.976), "23.976 fps");
        assert_eq!(fps_label(25.0), "25 fps");
        assert_eq!(fps_label(f64::NAN), "");
        assert_eq!(channel_label(6), "5.1");
        assert_eq!(codec_name("hevc"), "HEVC (H.265)");
        assert_eq!(codec_name("weird"), "WEIRD");
    }

    #[test]
    fn output() {
        assert_eq!(output_label(HdrKind::Hdr10, true, "pq", true), "HDR, sent to the screen as HDR");
        assert_eq!(output_label(HdrKind::Hdr10, true, "bt.1886", false), "Tone-mapped to SDR (Windows HDR is off)");
        assert_eq!(output_label(HdrKind::Hdr10, false, "pq", true), "Tone-mapped to SDR (SDR player)");
        assert_eq!(output_label(HdrKind::Sdr, false, "", false), "SDR");
    }

    #[test]
    fn gathers_rows() {
        let p: HashMap<&str, &str> = [
            ("video-params/w", "3840"),
            ("video-params/h", "2160"),
            ("current-tracks/video/codec", "hevc"),
            ("video-params/gamma", "pq"),
            ("container-fps", "23.976"),
            ("video-params/hw-pixelformat", "p010"),
            ("current-tracks/audio/lang", "eng"),
            ("current-tracks/audio/codec", "eac3"),
            ("audio-params/channel-count", "6"),
            ("video-target-params/gamma", "pq"),
        ]
        .into_iter()
        .collect();
        let get = |k: &str| p.get(k).map(|v| v.to_string());
        let i = gather(&get, true, true);
        assert_eq!(i.badge, "HDR10");
        let row = |k: &str| i.rows.iter().find(|r| r.0 == k).map(|r| r.1.clone()).unwrap_or_default();
        assert_eq!(row("Resolution"), "3840 x 2160 (4K)");
        assert_eq!(row("Bit depth"), "10-bit");
        assert_eq!(row("Audio"), "English, E-AC-3 5.1");
        assert_eq!(row("Subtitles"), "Off");
        assert_eq!(row("Output"), "HDR, sent to the screen as HDR");
        assert!(i.text().contains("Frame rate: 23.976 fps"));
        assert!(i.rows.iter().all(|(k, _)| !k.contains(':')));
    }
}
