package dev.flick.android

import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FlickCommandsTest {

    private fun parse(line: String) = CommandLineParser.parse(line)

    @Test
    fun parsesEveryCommand() {
        assertEquals(FlickCommand.Tap(CommandTarget.Element(12)), parse("tap #12"))
        assertEquals(FlickCommand.Tap(CommandTarget.Pixel(288.0, 1003.0)), parse("tap 288 1003"))
        assertEquals(FlickCommand.Tap(CommandTarget.Pixel(12.5, 34.0)), parse("tap 12.5, 34"))
        assertEquals(FlickCommand.Type(CommandTarget.Element(3), "lofi beats"), parse("type #3 \"lofi beats\""))
        assertEquals(FlickCommand.Type(null, "pizza near me"), parse("type \"pizza near me\""))
        assertEquals(FlickCommand.Enter, parse("enter"))
        assertEquals(FlickCommand.Enter, parse("press enter"))
        assertEquals(FlickCommand.Focus(CommandTarget.Element(4)), parse("focus #4"))
        assertEquals(FlickCommand.Point(CommandTarget.Element(7), "display"), parse("point #7 \"display\""))
        assertEquals(FlickCommand.Point(CommandTarget.Pixel(260.0, 612.0), null), parse("point 260 612"))
        assertEquals(FlickCommand.Scroll(ScrollDirection.Down), parse("scroll down"))
        assertEquals(FlickCommand.OpenApp("google maps"), parse("open \"google maps\""))
        assertEquals(FlickCommand.Back, parse("back"))
        assertEquals(FlickCommand.Home, parse("Home"))
        assertEquals(FlickCommand.Wait(CommandLineParser.DEFAULT_WAIT_MILLIS), parse("wait"))
        assertEquals(FlickCommand.Wait(3_000), parse("wait 3000"))
        assertEquals(FlickCommand.Done, parse("done"))
        assertEquals(FlickCommand.Ignore, parse("ignore"))
    }

    @Test
    fun ordinarySpeechNeverTurnsIntoAnAction() {
        assertNull(parse("tap the plus button at the bottom."))
        assertNull(parse("open the clock and tap alarms"))
        assertNull(parse("scroll down to see more"))
        assertNull(parse("go back"))
        assertNull(parse("all done, your alarm is set."))
        assertNull(parse("type your password yourself"))
        assertNull(parse("tap #twelve"))
    }

    @Test
    fun malformedCommandsAreSpeechToo() {
        assertNull(parse("type #3 \"\""))
        assertNull(parse("open \"\""))
        assertNull(parse("scroll sideways"))
        assertNull(parse("launch_rocket #1"))
        assertNull(parse("tap 12"))
    }

    @Test
    fun forgivesListMarkersInlineCodeATrailingFullStopAndCurlyQuotes() {
        assertEquals(FlickCommand.Tap(CommandTarget.Element(5)), parse("- tap #5"))
        assertEquals(FlickCommand.Tap(CommandTarget.Element(5)), parse("`tap #5`"))
        assertEquals(FlickCommand.Done, parse("done."))
        assertEquals(FlickCommand.OpenApp("clock"), parse("open “clock”"))
    }

    @Test
    fun typedTextKeepsItsQuotesColonsAndFullStops() {
        assertEquals(FlickCommand.Type(CommandTarget.Element(2), "he said \"hi\""), parse("type #2 \"he said \\\"hi\\\"\""))
        assertEquals(FlickCommand.Type(null, "time: 7:30."), parse("type \"time: 7:30.\""))
    }

    @Test
    fun waitsAreKeptShort() {
        assertEquals(FlickCommand.Wait(5_000), parse("wait 60000"))
        assertEquals(FlickCommand.Wait(100), parse("wait 1"))
    }

    @Test
    fun commandsThatChangeTheScreenALotEndTheTurn() {
        assertFalse(FlickCommand.Tap(CommandTarget.Element(1)).alwaysEndsTurn)
        assertFalse(FlickCommand.Type(null, "x").alwaysEndsTurn)
        assertFalse(FlickCommand.Focus(CommandTarget.Element(1)).alwaysEndsTurn)
        assertTrue(FlickCommand.Enter.alwaysEndsTurn)
        assertTrue(FlickCommand.OpenApp("clock").alwaysEndsTurn)
        assertTrue(FlickCommand.Scroll(ScrollDirection.Up).alwaysEndsTurn)
        assertTrue(FlickCommand.Back.alwaysEndsTurn)
        assertTrue(FlickCommand.Done.alwaysEndsTurn)
        assertTrue(FlickCommand.Point(CommandTarget.Element(1), null).alwaysEndsTurn)
    }

    @Test
    fun aLineSplitAcrossChunksWaitsForItsEnd() {
        val replyParser = StreamingReplyParser()
        assertEquals(emptyList<ReplyLine>(), replyParser.feed("work"))
        assertEquals(listOf(ReplyLine.Speech("working it out.")), replyParser.feed("ing it out.\nta"))
        assertEquals(emptyList<ReplyLine>(), replyParser.feed("p #"))
        assertEquals(
            listOf(
                ReplyLine.Command(FlickCommand.Tap(CommandTarget.Element(14)), "tap #14"),
                ReplyLine.Command(FlickCommand.Tap(CommandTarget.Element(9)), "tap #9"),
            ),
            replyParser.feed("14\r\ntap #9\n"),
        )
        // The last line has no line break: it comes out when the stream ends.
        assertEquals(emptyList<ReplyLine>(), replyParser.feed("done"))
        assertEquals(listOf(ReplyLine.Command(FlickCommand.Done, "done")), replyParser.finish())
    }

    @Test
    fun aCommandSplitInsideItsQuotesIsStillOneCommand() {
        val replyParser = StreamingReplyParser()
        val lines = listOf("type #3 \"lo", "fi be", "ats\"\nent", "er\n").flatMap(replyParser::feed) + replyParser.finish()
        assertEquals(
            listOf(
                ReplyLine.Command(FlickCommand.Type(CommandTarget.Element(3), "lofi beats"), "type #3 \"lofi beats\""),
                ReplyLine.Command(FlickCommand.Enter, "enter"),
            ),
            lines,
        )
    }

    @Test
    fun reasoningIsNeverSpokenOrRunEvenAcrossLinesAndChunks() {
        val replyParser = StreamingReplyParser()
        val lines = listOf("<thi", "nk>the user wants\ntap #1 maybe</th", "ink>tapping two.\ntap #2\n")
            .flatMap(replyParser::feed) + replyParser.finish()
        assertEquals(
            listOf(ReplyLine.Speech("tapping two."), ReplyLine.Command(FlickCommand.Tap(CommandTarget.Element(2)), "tap #2")),
            lines,
        )
    }

    @Test
    fun codeFencesAndMarkdownAreNotSpoken() {
        val replyParser = StreamingReplyParser()
        val lines = replyParser.feed("**on it.**\n```text\ntap #4\n```\n") + replyParser.finish()
        assertEquals(
            listOf(ReplyLine.Speech("on it."), ReplyLine.Command(FlickCommand.Tap(CommandTarget.Element(4)), "tap #4")),
            lines,
        )
    }

    @Test
    fun streamedChunksBecomeLinesAsSoonAsEachEnds() = runBlocking {
        val lines = flowOf("opening the clock.\nop", "en \"clock\"").replyLines().toList()
        assertEquals(
            listOf(
                ReplyLine.Speech("opening the clock."),
                ReplyLine.Command(FlickCommand.OpenApp("clock"), "open \"clock\""),
            ),
            lines,
        )
    }
}
