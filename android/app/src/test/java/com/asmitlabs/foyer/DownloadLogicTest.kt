package com.asmitlabs.foyer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DownloadLogicTest {
    private val gb = 1L shl 30

    @Test fun reserveIsOneGbOrFivePercent() {
        assertEquals(gb, storageReserve(128 * gb))
        assertEquals(16 * gb / 20, storageReserve(16 * gb))
        assertEquals(0L, storageReserve(-1))
    }

    @Test fun roomCountsTheQueue() {
        // 20 GB free on a 128 GB phone, 5 GB still to fetch: 14 GB left for new downloads.
        assertEquals(14 * gb, roomForDownloads(20 * gb, 128 * gb, 5 * gb))
        assertTrue(roomForDownloads(gb / 2, 128 * gb, 0) < 0)
    }

    @Test fun seekingToTheEndIsNotWatching() {
        assertFalse(watchedEnough(played = 12.0, startPos = 0.0, endPos = 2990.0, duration = 3000.0, reachedEnd = true))
        assertTrue(watchedEnough(played = 2900.0, startPos = 0.0, endPos = 2990.0, duration = 3000.0, reachedEnd = false))
        // Resumed at 40 minutes of 50, watched the rest.
        assertTrue(watchedEnough(played = 590.0, startPos = 2400.0, endPos = 3000.0, duration = 3000.0, reachedEnd = true))
        // Stopped well before the end.
        assertFalse(watchedEnough(played = 2000.0, startPos = 0.0, endPos = 2000.0, duration = 3000.0, reachedEnd = false))
        assertFalse(watchedEnough(played = 100.0, startPos = 0.0, endPos = 100.0, duration = 0.0, reachedEnd = true))
    }

    @Test fun contentRange() {
        assertEquals(100L to 5000L, parseContentRange("bytes 100-4999/5000"))
        assertEquals(0L to null, parseContentRange("bytes 0-99/*"))
        assertEquals(null to null, parseContentRange(null))
        assertEquals(null to null, parseContentRange("junk"))
    }

    @Test fun fileNames() {
        assertEquals("abc_1-2.mkv", localFileName("abc_1-2", "Show S01E01.MKV"))
        assertEquals("abc.bin", localFileName("abc", "no extension"))
        assertEquals("abc.bin", localFileName("abc", "weird.e x"))
    }

    @Test(expected = IllegalArgumentException::class) fun badIdsAreRefused() {
        localFileName("../etc", "a.mkv")
    }

    @Test fun afterWatchDefaultsToAsk() {
        assertEquals(AfterWatch.Ask, AfterWatch.of(null))
        assertEquals(AfterWatch.Delete, AfterWatch.of("delete"))
        assertEquals(AfterWatch.Ask, AfterWatch.of("nonsense"))
    }

    @Test fun sizesAndProgress() {
        assertEquals("4.00 GB", humanBytes(4 * gb))
        assertEquals("1.5 MB", humanBytes(1_572_864))
        assertEquals("", humanBytes(-1))
        assertEquals(50, progressPercent(50, 100))
        assertEquals(0, progressPercent(50, -1))
        assertEquals(100, progressPercent(150, 100))
    }

    @Test fun pendingStatuses() {
        assertTrue(DlStatus.WaitingWifi.pending)
        assertFalse(DlStatus.Paused.pending)
        assertFalse(DlStatus.StorageFull.pending)
    }
}
