package dev.swoop.android

import org.junit.Assert.assertEquals
import org.junit.Test

class SwoopReplyParserTest {

    private fun actionOf(reply: String) = SwoopReplyParser.parse(reply).action

    @Test
    fun parsesPointAndStripsTagFromSpokenText() {
        val reply = SwoopReplyParser.parse("tap display up near the top. [POINT:260,612:display]")
        assertEquals("tap display up near the top.", reply.spokenText)
        assertEquals(SwoopAction.Point(ScreenshotPixelCoordinate(260.0, 612.0), "display"), reply.action)
    }

    @Test
    fun pointNoneAndMissingTagMeanNothingToDo() {
        val pointNoneReply = SwoopReplyParser.parse("an api is a menu for programs. [POINT:none]")
        assertEquals("an api is a menu for programs.", pointNoneReply.spokenText)
        assertEquals(SwoopAction.Nothing, pointNoneReply.action)
        val untaggedReply = SwoopReplyParser.parse("hey there")
        assertEquals("hey there", untaggedReply.spokenText)
        assertEquals(SwoopAction.Nothing, untaggedReply.action)
        assertEquals(false, untaggedReply.endsWithTag)
        assertEquals(true, pointNoneReply.endsWithTag)
    }

    @Test
    fun acceptsPointWithoutLabelWithSpacesDecimalsAndTheMacScreenSuffix() {
        assertEquals(SwoopAction.Point(ScreenshotPixelCoordinate(12.0, 34.0), null), actionOf("here [POINT: 12 , 34 ]"))
        assertEquals(
            SwoopAction.Point(ScreenshotPixelCoordinate(12.5, 34.25), "save"),
            actionOf("here [POINT:12.5,34.25:save:screen2]"),
        )
        assertEquals(SwoopAction.Point(ScreenshotPixelCoordinate(1.0, 2.0), null), actionOf("here [POINT:1,2:screen1]"))
    }

    @Test
    fun tagInTheMiddleOfTheReplyIsIgnored() {
        assertEquals(SwoopAction.Nothing, actionOf("the tag looks like [TAP:1,2:x] and then more words"))
    }

    @Test
    fun onlyTheLastTagActsAndEarlierTagsAreNeverSpoken() {
        val reply = SwoopReplyParser.parse("typing it. [TYPE:270,90:lofi] wrong spot, fixing. [TAP:290,163:search]")
        assertEquals(SwoopAction.Tap(ScreenshotPixelCoordinate(290.0, 163.0), "search"), reply.action)
        assertEquals("typing it. wrong spot, fixing.", reply.spokenText)
    }

    @Test
    fun historyKeepsTheTagSoTheModelKeepsUsingTags() {
        assertEquals("tapping add. [TAP:1,2:add]", SwoopReplyParser.parse("tapping add. [TAP:1,2:add]").replyForHistory)
    }

    @Test
    fun reasoningBlocksAreNeverSpoken() {
        val reply = SwoopReplyParser.parse("<think>the user wants wifi</think>tap wi-fi. [POINT:5,6:wi-fi]")
        assertEquals("tap wi-fi.", reply.spokenText)
    }

    @Test
    fun doneAndIgnoreTags() {
        val doneReply = SwoopReplyParser.parse("you're all set, seven am is on. [DONE]")
        assertEquals("you're all set, seven am is on.", doneReply.spokenText)
        assertEquals(SwoopAction.Done, doneReply.action)
        assertEquals(SwoopAction.Ignore, actionOf("[IGNORE]"))
    }

    @Test
    fun parsesEveryAction() {
        assertEquals(SwoopAction.Tap(ScreenshotPixelCoordinate(288.0, 1003.0), "add alarm"), actionOf("tapping add. [TAP:288,1003:add alarm]"))
        assertEquals(
            SwoopAction.Type(ScreenshotPixelCoordinate(100.0, 200.0), "pizza near me", pressEnter = false),
            actionOf("typing. [TYPE:100,200:pizza near me]"),
        )
        assertEquals(
            SwoopAction.Type(ScreenshotPixelCoordinate(100.0, 200.0), "time: 7:30", pressEnter = true),
            actionOf("searching. [TYPE_ENTER:100,200:time: 7:30]"),
        )
        assertEquals(SwoopAction.Scroll(ScrollDirection.Down), actionOf("scrolling. [SCROLL:down]"))
        assertEquals(SwoopAction.OpenApp("google maps"), actionOf("opening maps. [OPEN:google maps]"))
        assertEquals(SwoopAction.Back, actionOf("going back. [BACK]"))
        assertEquals(SwoopAction.Home, actionOf("going home. [home]"))
        assertEquals(SwoopAction.Wait, actionOf("still loading. [WAIT]"))
    }

    @Test
    fun malformedActionsNeverTurnIntoATap() {
        assertEquals(SwoopAction.Nothing, actionOf("oops [TAP:somewhere]"))
        assertEquals(SwoopAction.Nothing, actionOf("oops [TYPE:1,2:]"))
        assertEquals(SwoopAction.Nothing, actionOf("oops [SCROLL:sideways]"))
        assertEquals(SwoopAction.Nothing, actionOf("oops [OPEN:]"))
        assertEquals(SwoopAction.Nothing, actionOf("oops [LAUNCH_ROCKET:1,2]"))
    }

    @Test
    fun mapsScreenshotPixelsToScreenPixels() {
        val screenPoint = ScreenshotToScreenCoordinateMapper.mapToScreen(
            screenshotCoordinate = ScreenshotPixelCoordinate(288.0, 640.0),
            screenshotWidthInPixels = 576,
            screenshotHeightInPixels = 1280,
            screenWidthInPixels = 1080,
            screenHeightInPixels = 2400,
        )
        assertEquals(540f, screenPoint.x, 0.01f)
        assertEquals(1200f, screenPoint.y, 0.01f)
    }

    @Test
    fun clampsCoordinatesOutsideTheScreenshot() {
        val screenPoint = ScreenshotToScreenCoordinateMapper.mapToScreen(
            screenshotCoordinate = ScreenshotPixelCoordinate(9999.0, 9999.0),
            screenshotWidthInPixels = 576,
            screenshotHeightInPixels = 1280,
            screenWidthInPixels = 1080,
            screenHeightInPixels = 2400,
        )
        assertEquals(1080f, screenPoint.x, 0.01f)
        assertEquals(2400f, screenPoint.y, 0.01f)
    }
}
