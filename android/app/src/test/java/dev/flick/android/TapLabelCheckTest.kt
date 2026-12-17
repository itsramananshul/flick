package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TapLabelCheckTest {

    @Test
    fun refusesTheWrongKeyOnAKeypad() {
        assertFalse(TapLabelCheck.fits("7", "5"))
        assertFalse(TapLabelCheck.fits("4", "Plus"))
        assertFalse(TapLabelCheck.fits("=", "Clear"))
        assertFalse(TapLabelCheck.fits("15", "16"))
    }

    @Test
    fun acceptsTheSameKeyHoweverItIsWritten() {
        assertTrue(TapLabelCheck.fits("7", "7"))
        assertTrue(TapLabelCheck.fits("+", "Plus"))
        assertTrue(TapLabelCheck.fits("plus", "+"))
        assertTrue(TapLabelCheck.fits("×", "Multiplication"))
        assertTrue(TapLabelCheck.fits("equals", "Equal"))
        assertTrue(TapLabelCheck.fits("4 button", "4"))
        assertTrue(TapLabelCheck.fits("seven", "7"))
    }

    @Test
    fun isLenientAboutWordingOnOrdinaryControls() {
        assertTrue(TapLabelCheck.fits("search icon", "Search"))
        assertTrue(TapLabelCheck.fits("add", "Add alarm"))
        assertTrue(TapLabelCheck.fits("plus", "Add alarm"))
        assertTrue(TapLabelCheck.fits("x", "Close"))
        assertTrue(TapLabelCheck.fits("4", "4 Wednesday"))
        assertTrue(TapLabelCheck.fits("wi-fi", "Wi-Fi"))
        assertTrue(TapLabelCheck.fits("anything", null))
        assertFalse(TapLabelCheck.fits("settings", "More options"))
    }

    @Test
    fun aFieldMatchesByWhatItHolds() {
        assertTrue(TapLabelCheck.fits("lofi beats", null, "lofi beats"))
    }

    @Test
    fun parsesTheLabelOnATap() {
        assertEquals(
            FlickCommand.Tap(CommandTarget.Element(14), "7"),
            CommandLineParser.parse("tap #14 \"7\""),
        )
        assertEquals(FlickCommand.Tap(CommandTarget.Element(14)), CommandLineParser.parse("tap #14"))
    }
}
