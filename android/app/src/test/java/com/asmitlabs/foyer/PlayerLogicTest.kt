package com.asmitlabs.foyer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerLogicTest {
    @Test fun formatsTimes() {
        assertEquals("0:00", formatTime(0.0))
        assertEquals("0:59", formatTime(59.9))
        assertEquals("1:15", formatTime(75.0))
        assertEquals("1:02:05", formatTime(3725.0))
        assertEquals("10:00:00", formatTime(36000.0))
    }

    @Test fun badTimesShowZero() {
        assertEquals("0:00", formatTime(Double.NaN))
        assertEquals("0:00", formatTime(-5.0))
        assertEquals("0:00", formatTime(Double.POSITIVE_INFINITY))
    }

    @Test fun seekStaysInsideVideo() {
        assertEquals(0.0, seekTarget(5.0, 100.0, -10.0), 0.0)
        assertEquals(100.0, seekTarget(95.0, 100.0, 10.0), 0.0)
        assertEquals(40.0, seekTarget(30.0, 100.0, 10.0), 0.0)
        assertEquals(500.0, seekTarget(490.0, 0.0, 10.0), 0.0)
    }

    @Test fun speedLabels() {
        assertEquals("1\u00D7", speedLabel(1.0))
        assertEquals("1.5\u00D7", speedLabel(1.5))
        assertEquals("0.75\u00D7", speedLabel(0.75))
    }

    @Test fun resumeRules() {
        assertNull(resumeStart(3.0, 600.0))
        assertNull(resumeStart(590.0, 600.0))
        assertEquals(120.0, resumeStart(120.0, 600.0)!!, 0.0)
        assertEquals(120.0, resumeStart(120.0, 0.0)!!, 0.0)
        assertTrue(shouldClearResume(580.0, 600.0))
        assertTrue(!shouldClearResume(100.0, 600.0))
    }

    private val fake = mapOf(
        "track-list/0/type" to "video", "track-list/0/id" to "1",
        "track-list/1/type" to "audio", "track-list/1/id" to "1", "track-list/1/lang" to "eng",
        "track-list/1/codec" to "ac3", "track-list/1/demux-channel-count" to "6", "track-list/1/selected" to "yes",
        "track-list/2/type" to "audio", "track-list/2/id" to "2", "track-list/2/lang" to "hin",
        "track-list/2/title" to "Director commentary", "track-list/2/codec" to "aac", "track-list/2/demux-channel-count" to "2",
        "track-list/3/type" to "sub", "track-list/3/id" to "1", "track-list/3/lang" to "eng", "track-list/3/external" to "yes",
        "track-list/4/type" to "sub", "track-list/4/id" to "2",
    )

    @Test fun parsesTracks() {
        val tracks = parseTracks(6) { fake[it] }
        assertEquals(4, tracks.size) // the video track and the one with no type are skipped
        val a = tracks.filter { it.kind == TrackKind.Audio }
        assertEquals(2, a.size)
        assertTrue(a[0].selected)
        assertEquals("English - AC3 5.1", trackLabel(a[0]))
        assertEquals("Hindi - Director commentary - AAC stereo", trackLabel(a[1]))
        val s = tracks.filter { it.kind == TrackKind.Sub }
        assertEquals("English - external", trackLabel(s[0]))
        assertEquals("Track 2", trackLabel(s[1]))
    }

    @Test fun unknownLanguageIsUppercased() {
        assertEquals("XYZ", languageName("xyz"))
        assertEquals("", languageName("und"))
    }

    @Test fun subtitleSizes() {
        assertEquals("100%", subScaleLabel(1.0))
        assertEquals("60%", subScaleLabel(0.6))
        assertEquals("170%", subScaleLabel(1.7))
        assertTrue(1.0 in SUB_SCALES)
        assertEquals(1.4, cleanSubScale(1.4f), 0.0001)
        assertEquals(1.0, cleanSubScale(Float.NaN), 0.0)
        assertEquals(1.0, cleanSubScale(0f), 0.0)
        assertEquals(1.0, cleanSubScale(9f), 0.0)
    }

    @Test fun pipShapes() {
        assertNull(pipAspect(0, 1080))
        assertNull(pipAspect(1920, 0))
        assertEquals(1920 to 1080, pipAspect(1920, 1080))
        assertEquals(1080 to 1920, pipAspect(1080, 1920))
        assertEquals(238 to 100, pipAspect(3840, 1200)) // 3.2:1 is wider than Android allows
        assertEquals(100 to 238, pipAspect(400, 2000))
    }

    @Test fun timeLeft() {
        assertEquals("23 min left", timeLeftLabel(1220, 2600))
        assertEquals("Less than a minute left", timeLeftLabel(2570, 2600))
        assertEquals("Stopped at 12:00", timeLeftLabel(720, 0))
    }
}
