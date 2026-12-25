package com.asmitlabs.foyer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SubtitleLogicTest {
    private fun f(name: String) = Item(name, name, "application/octet-stream", 100, "")

    @Test fun sidecarsMatchByName() {
        val files = listOf(
            f("Show S01E02.mkv"), f("Show S01E03.mkv"),
            f("Show S01E02.srt"), f("Show S01E02.en.srt"), f("Show S01E02.eng.forced.ass"), f("Show S01E02.Spanish.vtt"),
            f("Show S01E03.en.srt"), f("notes.txt"),
        )
        val s = sidecarsFor("Show S01E02.mkv", files)
        assertEquals(4, s.size)
        assertEquals("", s[0].lang)
        assertEquals("en", s[1].lang)
        assertEquals("eng", s[2].lang)
        assertTrue(s[2].forced)
        assertEquals("es", s[3].lang)
        assertFalse(s.any { it.item.name.startsWith("Show S01E03") })
    }

    @Test fun oneVideoTakesEverySubtitle() {
        val files = listOf(f("Movie.2019.1080p.mkv"), f("Movie.2019.en.srt"), f("subs.fr.srt"))
        val s = sidecarsFor("Movie.2019.1080p.mkv", files)
        assertEquals(2, s.size)
        assertEquals(setOf("en", "fr"), s.map { it.lang }.toSet())
    }

    @Test fun titles() {
        assertEquals("English, forced", sidecarTitle(Sidecar(f("a.en.forced.srt"), "en", forced = true, hi = false)))
        assertEquals("a.srt", sidecarTitle(Sidecar(f("a.srt"), "", forced = false, hi = false)))
    }
}
