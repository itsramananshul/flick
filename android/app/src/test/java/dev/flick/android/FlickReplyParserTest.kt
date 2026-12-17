package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Test

class FlickReplyParserTest {

    private fun actionOf(reply: String) = FlickReplyParser.parse(reply).action

    @Test
    fun parsesPointAndStripsTagFromSpokenText() {
        val reply = FlickReplyParser.parse("tap display up near the top. [POINT:260,612:display]")
        assertEquals("tap display up near the top.", reply.spokenText)
        assertEquals(FlickAction.Point(ScreenshotPixelCoordinate(260.0, 612.0), "display"), reply.action)
    }

    @Test
    fun pointNoneAndMissingTagMeanNothingToDo() {
        val pointNoneReply = FlickReplyParser.parse("an api is a menu for programs. [POINT:none]")
        assertEquals("an api is a menu for programs.", pointNoneReply.spokenText)
        assertEquals(FlickAction.Nothing, pointNoneReply.action)
        val untaggedReply = FlickReplyParser.parse("hey there")
        assertEquals("hey there", untaggedReply.spokenText)
        assertEquals(FlickAction.Nothing, untaggedReply.action)
        assertEquals(false, untaggedReply.endsWithTag)
        assertEquals(true, pointNoneReply.endsWithTag)
    }

    @Test
    fun acceptsPointWithoutLabelWithSpacesDecimalsAndTheMacScreenSuffix() {
        assertEquals(FlickAction.Point(ScreenshotPixelCoordinate(12.0, 34.0), null), actionOf("here [POINT: 12 , 34 ]"))
        assertEquals(
            FlickAction.Point(ScreenshotPixelCoordinate(12.5, 34.25), "save"),
            actionOf("here [POINT:12.5,34.25:save:screen2]"),
        )
        assertEquals(FlickAction.Point(ScreenshotPixelCoordinate(1.0, 2.0), null), actionOf("here [POINT:1,2:screen1]"))
    }

    @Test
    fun tagInTheMiddleOfTheReplyIsIgnored() {
        assertEquals(FlickAction.Nothing, actionOf("the tag looks like [TAP:1,2:x] and then more words"))
    }

    @Test
    fun onlyTheLastTagActsAndEarlierTagsAreNeverSpoken() {
        val reply = FlickReplyParser.parse("typing it. [TYPE:270,90:lofi] wrong spot, fixing. [TAP:290,163:search]")
        assertEquals(FlickAction.Tap(ScreenshotPixelCoordinate(290.0, 163.0), "search"), reply.action)
        assertEquals("typing it. wrong spot, fixing.", reply.spokenText)
    }

    @Test
    fun historyKeepsTheTagSoTheModelKeepsUsingTags() {
        assertEquals("tapping add. [TAP:1,2:add]", FlickReplyParser.parse("tapping add. [TAP:1,2:add]").replyForHistory)
    }

    @Test
    fun reasoningBlocksAreNeverSpoken() {
        val reply = FlickReplyParser.parse("<think>the user wants wifi</think>tap wi-fi. [POINT:5,6:wi-fi]")
        assertEquals("tap wi-fi.", reply.spokenText)
    }

    @Test
    fun doneAndIgnoreTags() {
        val doneReply = FlickReplyParser.parse("you're all set, seven am is on. [DONE]")
        assertEquals("you're all set, seven am is on.", doneReply.spokenText)
        assertEquals(FlickAction.Done, doneReply.action)
        assertEquals(FlickAction.Ignore, actionOf("[IGNORE]"))
    }

    @Test
    fun parsesEveryAction() {
        assertEquals(FlickAction.Tap(ScreenshotPixelCoordinate(288.0, 1003.0), "add alarm"), actionOf("tapping add. [TAP:288,1003:add alarm]"))
        assertEquals(
            FlickAction.Type(ScreenshotPixelCoordinate(100.0, 200.0), "pizza near me", pressEnter = false),
            actionOf("typing. [TYPE:100,200:pizza near me]"),
        )
        assertEquals(
            FlickAction.Type(ScreenshotPixelCoordinate(100.0, 200.0), "time: 7:30", pressEnter = true),
            actionOf("searching. [TYPE_ENTER:100,200:time: 7:30]"),
        )
        assertEquals(FlickAction.Scroll(ScrollDirection.Down), actionOf("scrolling. [SCROLL:down]"))
        assertEquals(FlickAction.OpenApp("google maps"), actionOf("opening maps. [OPEN:google maps]"))
        assertEquals(FlickAction.Back, actionOf("going back. [BACK]"))
        assertEquals(FlickAction.Home, actionOf("going home. [home]"))
        assertEquals(FlickAction.Wait, actionOf("still loading. [WAIT]"))
    }

    @Test
    fun malformedActionsNeverTurnIntoATap() {
        assertEquals(FlickAction.Nothing, actionOf("oops [TAP:somewhere]"))
        assertEquals(FlickAction.Nothing, actionOf("oops [TYPE:1,2:]"))
        assertEquals(FlickAction.Nothing, actionOf("oops [SCROLL:sideways]"))
        assertEquals(FlickAction.Nothing, actionOf("oops [OPEN:]"))
        assertEquals(FlickAction.Nothing, actionOf("oops [LAUNCH_ROCKET:1,2]"))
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
