package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HeardSpeechTest {

    @Test
    fun dropsALeadingWakeWordInTheFormsRecognizersHearIt() {
        assertEquals("set an alarm for seven", HeardSpeech.withoutWakeWord("Hey Flick, set an alarm for seven"))
        assertEquals("open maps", HeardSpeech.withoutWakeWord("ok click open maps"))
        assertEquals("what's this", HeardSpeech.withoutWakeWord("flick what's this"))
        assertEquals("", HeardSpeech.withoutWakeWord("hey flick!"))
    }

    @Test
    fun leavesOrdinarySpeechAlone() {
        assertEquals("set an alarm for seven", HeardSpeech.withoutWakeWord("set an alarm for seven"))
        assertEquals("these keys are flick", HeardSpeech.withoutWakeWord("these keys are flick"))
        assertFalse(HeardSpeech.startsWithWakeWord("these keys are flick"))
        assertTrue(HeardSpeech.startsWithWakeWord("Hey flick"))
        assertEquals("click the blue button", HeardSpeech.withoutWakeWord("click the blue button"))
    }

    @Test
    fun recognizesStopRequests() {
        assertTrue(HeardSpeech.isStopRequest("Stop!"))
        assertTrue(HeardSpeech.isStopRequest("hey flick, never mind"))
        assertTrue(HeardSpeech.isStopRequest("wait"))
        assertFalse(HeardSpeech.isStopRequest("stop the timer"))
        assertFalse(HeardSpeech.isStopRequest("where do i cancel my subscription"))
    }

    @Test
    fun filtersFlicksOwnVoiceButNotTheUser() {
        val flickSays = "okay, opening the calculator and adding forty seven and thirty eight."
        assertTrue(HeardSpeech.isLikelyEchoOf("opening the calculator", flickSays))
        assertTrue(HeardSpeech.isLikelyEchoOf("Adding forty-seven and thirty eight", flickSays))
        assertFalse(HeardSpeech.isLikelyEchoOf("no, use the google app instead", flickSays))
        assertFalse(HeardSpeech.isLikelyEchoOf("open the calculator", null))
        assertFalse(HeardSpeech.isLikelyEchoOf("make it fifty instead", flickSays))
    }
}
