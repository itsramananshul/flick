package dev.swoop.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HeardSpeechTest {

    @Test
    fun dropsALeadingWakeWordInTheFormsRecognizersHearIt() {
        assertEquals("set an alarm for seven", HeardSpeech.withoutWakeWord("Hey Swoop, set an alarm for seven"))
        assertEquals("open maps", HeardSpeech.withoutWakeWord("ok soup open maps"))
        assertEquals("what's this", HeardSpeech.withoutWakeWord("swoop what's this"))
        assertEquals("", HeardSpeech.withoutWakeWord("hey swoop!"))
    }

    @Test
    fun leavesOrdinarySpeechAlone() {
        assertEquals("set an alarm for seven", HeardSpeech.withoutWakeWord("set an alarm for seven"))
        assertEquals("these keys are swoop", HeardSpeech.withoutWakeWord("these keys are swoop"))
        assertFalse(HeardSpeech.startsWithWakeWord("these keys are swoop"))
        assertTrue(HeardSpeech.startsWithWakeWord("Hey swoop"))
        assertEquals("soup recipes for dinner", HeardSpeech.withoutWakeWord("soup recipes for dinner"))
    }

    @Test
    fun recognizesStopRequests() {
        assertTrue(HeardSpeech.isStopRequest("Stop!"))
        assertTrue(HeardSpeech.isStopRequest("hey swoop, never mind"))
        assertTrue(HeardSpeech.isStopRequest("wait"))
        assertFalse(HeardSpeech.isStopRequest("stop the timer"))
        assertFalse(HeardSpeech.isStopRequest("where do i cancel my subscription"))
    }
}
