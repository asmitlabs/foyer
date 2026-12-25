package com.asmitlabs.foyer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class EpisodesTest {
    private fun v(id: String, name: String) = Item(id, name, "video/x-matroska", 1, "")

    @Test fun episodeNumbers() {
        assertEquals(1 to 2, episodeNumber("Show.S01E02.1080p.mkv"))
        assertEquals(10 to 113, episodeNumber("show s10e113.mp4"))
        assertEquals(3 to 4, episodeNumber("Show 3x04 Title.mkv"))
        assertNull(episodeNumber("Movie 2019 1920x1080.mkv"))
        assertNull(episodeNumber("Gladiator.mkv"))
    }

    @Test fun naturalOrder() {
        assertTrue(naturalCompare("Episode 2.mkv", "Episode 10.mkv") < 0)
        assertTrue(naturalCompare("ep 010", "ep 9") > 0)
        assertEquals(0, naturalCompare("A.mkv", "a.mkv"))
    }

    @Test fun nextFollowsEpisodeNumbersNotNames() {
        val items = listOf(
            v("c", "Show S01E10.mkv"), v("a", "Show S01E02.mkv"), v("b", "Show S01E09.mkv"),
            Item("d", "Extras", "application/vnd.google-apps.folder", -1, ""), v("e", "Show S02E01.mkv"),
        )
        assertEquals("b", nextEpisode("a", items)?.id)
        assertEquals("c", nextEpisode("b", items)?.id)
        assertEquals("e", nextEpisode("c", items)?.id)
        assertNull(nextEpisode("e", items))
        assertNull(nextEpisode("zzz", items))
    }

    @Test fun nextWithoutEpisodeNumbersUsesNaturalOrder() {
        val items = listOf(v("2", "Part 10.mp4"), v("1", "Part 9.mp4"))
        assertEquals("2", nextEpisode("1", items)?.id)
    }

    @Test fun rememberedLanguages() {
        val tracks = listOf(
            Track(1, TrackKind.Audio, "", "jpn", "aac", 2, true, false),
            Track(2, TrackKind.Audio, "", "eng", "aac", 2, false, false),
            Track(1, TrackKind.Sub, "", "en", "subrip", 0, false, false),
        )
        assertEquals(2, pickTrack(tracks, TrackKind.Audio, "eng"))
        assertEquals(2, pickTrack(tracks, TrackKind.Audio, "en")) // same language, other code
        assertEquals(1, pickTrack(tracks, TrackKind.Sub, "eng"))
        assertNull(pickTrack(tracks, TrackKind.Audio, "hin"))
        assertNull(pickTrack(tracks, TrackKind.Audio, ""))
    }
}
