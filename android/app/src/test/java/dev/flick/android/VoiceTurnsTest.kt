package dev.flick.android

import dev.flick.android.VoiceTurns.Action
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceTurnsTest {
    private val turns = VoiceTurns()

    @Test fun cutPlaybackBeforeWordsAndSteerTheSameTask() {
        turns.speaking("Tap the first result")
        assertEquals(Action.CutSpeech, turns.onset(echoCancelled = true, now = 100))
        turns.finishedSpeaking(100)
        assertEquals(Action.Ignore, turns.onset(echoCancelled = true, now = 100))
        assertEquals(Action.Listening("use", true), turns.heard("use", false, true, 120))
        assertEquals(Action.Listening("use maps", false), turns.heard("use maps", false, true, 240))
        assertEquals(Action.Steer("use maps"), turns.heard("use maps", true, true, 400))
    }

    @Test fun interruptEvenWhenActingSilentlyAndResetBetweenUtterances() {
        repeat(2) {
            assertEquals(Action.Listening("actually", true), turns.heard("actually", false, true, 20))
            assertEquals(Action.Steer("actually go back"), turns.heard("actually go back", true, true, 350))
        }
    }

    @Test fun finalOnlyEngineCanStartWhileReplyIsPlayingOrSteerWhileBusy() {
        turns.speaking("All done")
        assertEquals(Action.Start("open photos"), turns.heard("Hey Flick, open photos", true, false, 0))
        assertEquals(Action.Steer("go back"), turns.heard("go back", true, true, 5))
    }

    @Test fun stopIsLocalAndDoesNotDisableTheNextRequest() {
        for (phrase in listOf("Stop!", "hey Flick, cancel", "wait")) {
            turns.speaking("Wait while I open it")
            assertEquals(Action.Stop, turns.heard(phrase, true, true, 0))
            turns.finishedSpeaking(50)
            assertEquals(Action.Start("open maps"), turns.heard("open maps", true, false, 100))
        }
    }

    @Test fun partialStopHaltsTheStepWithoutLosingTheGoal() {
        assertEquals(Action.Listening("stop", true), turns.heard("stop", false, true, 0))
        assertEquals(Action.Steer("stop the timer"), turns.heard("stop the timer", true, true, 250))
    }

    @Test fun unverifiedOnsetAndEchoDoNotInterrupt() {
        turns.speaking("Open the blue folder")
        assertEquals(Action.Ignore, turns.onset(echoCancelled = false, now = 0))
        assertEquals(Action.Ignore, turns.heard("the blue folder", false, true, 0))
        turns.finishedSpeaking(100)
        assertEquals(Action.Ignore, turns.heard("open the blue folder", true, true, 900))
        assertEquals(Action.Start("blue folder"), turns.heard("blue folder", true, false, 1700))
    }

    @Test fun distinguishAStopOrCorrectionFromResidualPlayback() {
        turns.speaking("Open the blue folder")
        assertEquals(Action.Stop, turns.heard("the blue folder stop", true, true, 0))
        assertEquals(Action.Steer("no the red folder instead"),
            turns.heard("no the red folder instead", true, true, 50))
        turns.speaking("Tap the red button to stop")
        assertEquals(Action.Ignore, turns.heard("red button to stop", true, true, 100))
    }

    @Test fun pushToTalkAcceptsRepeatedWordsAndLocalControls() {
        turns.speaking("Open Maps")
        turns.finishedSpeaking(0)
        assertEquals(Action.Start("open maps"), turns.heard("open maps", true, false, 10, pushToTalk = true))
        assertEquals(Action.Stop, turns.heard("cancel", true, true, 15, pushToTalk = true))
    }

    @Test fun ignoreSilenceAndAcknowledgeWakeWordWithoutSendingEmptyRequests() {
        assertEquals(Action.Ignore, turns.heard("", true, false, 0))
        assertEquals(Action.Acknowledge, turns.heard("Hey Flick", true, false, 0))
    }

    @Test fun onsetHoldsActionsOnlyUntilFinalOrTimeout() {
        assertEquals(Action.Ignore, turns.onset(echoCancelled = true, now = 100))
        assertEquals(900L, turns.actionDelay(200))
        assertEquals(0L, turns.actionDelay(1200))
        turns.onset(echoCancelled = true, now = 1400)
        assertEquals(Action.Steer("turn left"), turns.heard("turn left", true, true, 1650))
        assertEquals(0L, turns.actionDelay(1650))
    }

    @Test fun sustainedOnsetFiresOncePerBurstAndIgnoresImpulses() {
        val detector = SpeechOnset()
        repeat(2) {
            assertFalse(detector.feed(3000.0))
            repeat(10) { assertFalse(detector.feed(60.0)) }
            repeat(2) { assertFalse(detector.feed(1000.0)) }
            assertTrue(detector.feed(1000.0))
            repeat(10) { assertFalse(detector.feed(1000.0)) }
            repeat(10) { assertFalse(detector.feed(80.0)) }
        }
    }
}
