package com.asmitlabs.foyer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HdrLogicTest {
    private val hdr10 = DisplayHdr(hdr10 = true, hlg = false, dolbyVision = false)
    private val full = DisplayHdr(hdr10 = true, hlg = true, dolbyVision = true)

    @Test fun classify() {
        assertEquals(VideoDynamicRange.Pq, classifyVideo("bt.2020", "pq"))
        assertEquals(VideoDynamicRange.Hlg, classifyVideo("bt.2020", "HLG"))
        assertEquals(VideoDynamicRange.Sdr, classifyVideo("bt.709", "bt.1886"))
        assertEquals(VideoDynamicRange.Sdr, classifyVideo(null, null))
    }

    @Test fun sdrVideoNeverPassthrough() {
        assertEquals(HdrMode.Sdr, decideHdr(full, VideoDynamicRange.Sdr).mode)
    }

    @Test fun pqOnHdrDisplayPassesThrough() {
        val d = decideHdr(hdr10, VideoDynamicRange.Pq)
        assertEquals(HdrMode.Passthrough, d.mode)
        assertEquals("yes", d.options["target-colorspace-hint"])
        assertEquals("pq", d.options["target-trc"])
    }

    @Test fun hlgNeedsHlgOrPq() {
        assertEquals(HdrMode.Passthrough, decideHdr(full, VideoDynamicRange.Hlg).mode)
        assertEquals("hlg", decideHdr(full, VideoDynamicRange.Hlg).options["target-trc"])
        assertEquals(HdrMode.Passthrough, decideHdr(hdr10, VideoDynamicRange.Hlg).mode)
    }

    @Test fun sdrDisplayToneMaps() {
        val d = decideHdr(DisplayHdr.NONE, VideoDynamicRange.Pq)
        assertEquals(HdrMode.ToneMap, d.mode)
        assertEquals("bt.2390", d.options["tone-mapping"])
        assertEquals("bt.709", d.options["target-prim"])
        assertEquals(HdrMode.ToneMap, decideHdr(DisplayHdr.NONE, VideoDynamicRange.Hlg).mode)
    }

    @Test fun hlgOnlyDisplayToneMapsPq() {
        assertEquals(HdrMode.ToneMap, decideHdr(DisplayHdr(false, true, false), VideoDynamicRange.Pq).mode)
    }

    @Test fun baseOptions() {
        assertEquals("bt.2390", baseHdrOptions(DisplayHdr.NONE)["tone-mapping"])
        assertFalse(baseHdrOptions(DisplayHdr.NONE).containsKey("vo"))
        assertTrue(baseHdrOptions(hdr10)["vo"] == "gpu-next")
    }
}
