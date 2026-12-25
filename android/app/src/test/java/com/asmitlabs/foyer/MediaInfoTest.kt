package com.asmitlabs.foyer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class MediaInfoTest {
    @Test fun hdrKinds() {
        assertEquals(HdrKind.Sdr, hdrKind("bt.1886", null))
        assertEquals(HdrKind.Hdr10, hdrKind("pq", null))
        assertEquals(HdrKind.Hlg, hdrKind("hlg", ""))
        assertEquals(HdrKind.DolbyVision, hdrKind("pq", "8"))
        assertEquals(HdrKind.Hdr10, hdrKind("pq", "0"))
        assertEquals("Dolby Vision profile 8", hdrLabel(HdrKind.DolbyVision, "8"))
        assertEquals("HDR10", hdrLabel(HdrKind.Hdr10, null))
    }

    @Test fun resolutions() {
        assertEquals("3840 \u00D7 2160 (4K)", resolutionLabel(3840, 2160))
        assertEquals("1920 \u00D7 800 (1080p)", resolutionLabel(1920, 800))
        assertEquals("", resolutionLabel(null, 1080))
    }

    @Test fun bitDepths() {
        assertEquals(10, bitDepth("yuv420p10"))
        assertEquals(10, bitDepth("p010"))
        assertEquals(8, bitDepth("nv12"))
        assertEquals(8, bitDepth("yuv420p"))
        assertNull(bitDepth(null))
        assertNull(bitDepth("mediacodec"))
    }

    @Test fun frameRates() {
        assertEquals("23.976 fps", fpsLabel(23.976))
        assertEquals("25 fps", fpsLabel(25.0))
        assertEquals("", fpsLabel(Double.NaN))
    }

    @Test fun screens() {
        assertEquals("SDR screen", screenLabel(DisplayHdr.NONE))
        assertEquals("HDR screen (HDR10, HLG)", screenLabel(DisplayHdr(hdr10 = true, hlg = true, dolbyVision = false)))
    }
}
