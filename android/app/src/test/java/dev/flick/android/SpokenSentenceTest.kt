package dev.flick.android

import dev.flick.android.VoiceTurns.Action
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A fake recognizer: partials and finals at given times (uptime ms), through
 * the sentence joiner and the turn rules the service uses. The joiner's timer
 * fires exactly when it asks to be checked.
 */
private class FakeEars {
    val turns = VoiceTurns()
    var now = 0L
    var taskActive = false
    val actions = mutableListOf<Action>()
    val sentence = SpokenSentence(isStop = { turns.stopsNow(it, now) }, isEcho = { turns.isEcho(it, now) })

    fun partial(at: Long, words: String) {
        advanceTo(at)
        actions += turns.heard(sentence.partial(words, now), final = false, taskActive = taskActive, now = now)
    }

    fun final(at: Long, words: String) {
        advanceTo(at)
        sentence.final(words, now)?.let(::act)
    }

    /** Runs the joiner's timer up to [at]. */
    fun advanceTo(at: Long) {
        while (true) {
            val check = sentence.nextCheckAt() ?: break
            if (check > at) break
            now = maxOf(now, check)
            sentence.due(now)?.let(::act)
        }
        now = maxOf(now, at)
    }

    private fun act(text: String) {
        val action = turns.heard(text, final = true, taskActive = taskActive, now = now)
        actions += action
        if (action is Action.Start) taskActive = true
        if (action is Action.Stop) taskActive = false
    }

    val decisions get() = actions.filter { it !is Action.Listening && it != Action.Ignore }
}

class SpokenSentenceTest {

    @Test fun aLongArithmeticSentenceWithPausesIsOneInstruction() {
        // "open calculator and type 8 + 7 + 6 + 4 + 3 + 2 + one", with the
        // pauses that made the iPhone act on "2 + one" alone. The recognizer
        // ends a segment half a second after each burst of words.
        val ears = FakeEars()
        ears.partial(0, "open")
        ears.partial(300, "open calculator")
        ears.partial(700, "open calculator and type eight plus seven plus")
        ears.final(1_200, "open calculator and type eight plus seven plus")
        ears.partial(1_700, "six plus four")
        ears.partial(2_000, "six plus four plus three plus")
        ears.final(2_500, "six plus four plus three plus")
        // 1.3 s of quiet: more than the base 1.2 s, but the words end on "plus".
        ears.partial(3_300, "two plus one")
        ears.final(3_800, "two plus one")
        ears.advanceTo(4_999)
        assertTrue("nothing acted on while the sentence may go on", ears.decisions.isEmpty())
        ears.advanceTo(10_000)
        assertEquals(
            listOf(Action.Start("open calculator and type eight plus seven plus six plus four plus three plus two plus one")),
            ears.decisions,
        )
        // The caption shows the whole sentence so far, not only the newest piece.
        assertEquals(
            "open calculator and type eight plus seven plus six plus four plus three plus two plus one",
            ears.actions.filterIsInstance<Action.Listening>().last().words,
        )
    }

    @Test fun digitsAndOperatorsFromAFinalOnlyRecognizerJoinToo() {
        val ears = FakeEars()
        ears.final(1_000, "open calculator and type 8 + 7 +")
        ears.final(2_600, "6 + 4 + 3 +")
        ears.final(4_200, "2 + one")
        ears.advanceTo(20_000)
        assertEquals(listOf(Action.Start("open calculator and type 8 + 7 + 6 + 4 + 3 + 2 + one")), ears.decisions)
    }

    @Test fun aCompleteSentenceWaitsOnlyTheBaseSilence() {
        val ears = FakeEars()
        ears.partial(0, "open maps")
        ears.final(500, "open maps")
        ears.advanceTo(1_199)
        assertTrue(ears.decisions.isEmpty())
        ears.advanceTo(1_200)
        assertEquals(listOf(Action.Start("open maps")), ears.decisions)
    }

    @Test fun stopIsImmediateAndDropsTheWordsBeforeIt() {
        val ears = FakeEars()
        ears.final(1_000, "open calculator and type eight plus")
        ears.final(1_600, "stop")
        assertEquals("acted on as it was heard, not 1.8 s later", listOf(Action.Stop), ears.decisions)
        assertFalse(ears.sentence.isHolding)
        ears.advanceTo(60_000)
        assertEquals(listOf(Action.Stop), ears.decisions)

        // And over a running task, with nothing held.
        val busy = FakeEars().apply { taskActive = true }
        for (word in listOf("cancel", "wait")) busy.final(100, word)
        assertEquals(listOf(Action.Stop, Action.Stop), busy.decisions)
    }

    @Test fun aStopSaidOverFlicksOwnVoiceIsAlsoImmediate() {
        val ears = FakeEars().apply { taskActive = true }
        ears.turns.speaking("Open the blue folder")
        ears.final(200, "the blue folder stop")
        assertEquals(listOf(Action.Stop), ears.decisions)
    }

    @Test fun aPieceAfterTheTaskStartedSteersThatTask() {
        val ears = FakeEars()
        ears.final(500, "open calculator")
        ears.advanceTo(1_700)
        assertEquals(listOf(Action.Start("open calculator")), ears.decisions)
        // Said 1.5 s later, while the task runs: it goes into that task.
        ears.partial(3_200, "and type eight plus seven")
        ears.final(3_700, "and type eight plus seven")
        ears.advanceTo(10_000)
        assertEquals(
            listOf(Action.Start("open calculator"), Action.Steer("and type eight plus seven")),
            ears.decisions,
        )
    }

    @Test fun flicksOwnEchoIsNotJoinedToTheUsersSentence() {
        val ears = FakeEars()
        ears.turns.speaking("Opening the calculator now")
        ears.final(500, "type eight plus")
        ears.final(900, "opening the calculator now")
        ears.turns.finishedSpeaking(1_000)
        ears.final(1_800, "seven")
        ears.advanceTo(10_000)
        assertEquals(listOf(Action.Start("type eight plus seven")), ears.decisions)
    }

    @Test fun aSentenceIsActedOnAtTheThirtySecondCap() {
        // Pieces that always end on "plus", never 1.8 s apart.
        val ears = FakeEars()
        var t = 0L
        while (t < 30_000) {
            ears.final(t, "one plus")
            t += 1_500
        }
        assertTrue(ears.decisions.isEmpty())
        ears.advanceTo(30_000)
        assertEquals(listOf(Action.Start(List(20) { "one plus" }.joinToString(" "))), ears.decisions)
    }

    @Test fun holdToTalkTakesWhatWasHeld() {
        val sentence = SpokenSentence()
        assertNull(sentence.final("open calculator and", 0))
        assertEquals("open calculator and", sentence.take())
        assertFalse(sentence.isHolding)
        assertNull(sentence.nextCheckAt())
    }

    @Test fun wordsThatGoOn() {
        for (words in listOf("8 + 7 +", "6 -", "8 ×", "9 /", "add 3,", "eight plus", "two times", "open notes and",
            "then", "type 42", "2 + one", "and then.")) {
            assertTrue(words, SpokenSentence.goesOn(words))
        }
        for (words in listOf("open chrome", "stop", "search for lo-fi beats", "", "go back.")) {
            assertFalse(words, SpokenSentence.goesOn(words))
        }
    }
}
