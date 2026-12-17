package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenChangeTest {

    private val width = 360
    private val height = 800

    private fun screen(fill: Int = WHITE, paint: (IntArray) -> Unit = {}): ScreenThumbnail {
        val pixels = IntArray(width * height) { fill }
        paint(pixels)
        return ScreenThumbnail.fromArgbPixels(pixels, width, height)
    }

    /** Paints a rectangle, the way a digit or a highlight would appear. */
    private fun IntArray.fillRect(left: Int, top: Int, right: Int, bottom: Int, color: Int) {
        for (y in top until bottom) for (x in left until right) this[y * width + x] = color
    }

    @Test
    fun theThumbnailAveragesEachCellAndKeepsTheScreenShape() {
        val thumbnail = screen { pixels -> pixels.fillRect(0, 0, 5, 10, BLACK) }
        assertEquals(36, thumbnail.columns)
        assertEquals(80, thumbnail.rows)
        // Cell 0,0 is 10x10 pixels; half of it is black.
        assertEquals(127, thumbnail.brightnessAt(0, 0))
        assertEquals(255, thumbnail.brightnessAt(1, 0))
    }

    @Test
    fun anIdenticalScreenIsNoChange() {
        val difference = ScreenChange.compare(screen(), screen())
        assertFalse(difference.isVisible)
        assertFalse(difference.isLarge)
    }

    @Test
    fun aDigitAppearingIsAVisibleButSmallChange() {
        val before = screen()
        val after = screen { pixels -> pixels.fillRect(300, 120, 330, 170, BLACK) }
        val difference = ScreenChange.compare(before, after)
        assertTrue(difference.isVisible)
        assertFalse(difference.isLarge)
    }

    @Test
    fun aNewScreenIsALargeChange() {
        val difference = ScreenChange.compare(screen(), screen(fill = DARK_GREY))
        assertTrue(difference.isLarge)
    }

    @Test
    fun flicksOwnBubbleIsLeftOut() {
        val before = screen()
        val after = screen { pixels -> pixels.fillRect(300, 500, 360, 560, BLACK) }
        val bubbleArea = ScreenFraction(left = 300f / width, top = 500f / height, right = 1f, bottom = 560f / height)
        assertFalse(ScreenChange.compare(before, after, listOf(bubbleArea)).isVisible)
        assertTrue(ScreenChange.compare(before, after).isVisible)
    }

    @Test
    fun aRotatedScreenCountsAsAllChanged() {
        val portrait = screen()
        val landscape = ScreenThumbnail.fromArgbPixels(IntArray(800 * 360) { WHITE }, 800, 360)
        assertTrue(ScreenChange.compare(portrait, landscape).isLarge)
    }

    @Test
    fun theSameActionsWithoutEffectAreWarnedThenSkippedThenStuck() {
        val repeatGuard = RepeatGuard()
        assertFalse(repeatGuard.shouldSkip("tap #5"))
        assertEquals(RepeatGuard.TurnVerdict.Fine, repeatGuard.finishTurn(screenChanged = false))

        assertFalse(repeatGuard.shouldSkip("tap #5"))
        assertEquals(RepeatGuard.TurnVerdict.Repeated(listOf("tap #5")), repeatGuard.finishTurn(screenChanged = false))

        assertTrue(repeatGuard.shouldSkip("tap #5"))
        assertEquals(RepeatGuard.TurnVerdict.Stuck(listOf("tap #5")), repeatGuard.finishTurn(screenChanged = false))
    }

    @Test
    fun repeatingWhileTheScreenKeepsChangingIsProgress() {
        val repeatGuard = RepeatGuard()
        repeat(4) {
            assertFalse(repeatGuard.shouldSkip("scroll down"))
            assertEquals(RepeatGuard.TurnVerdict.Fine, repeatGuard.finishTurn(screenChanged = true))
        }
    }

    @Test
    fun aDifferentTurnOrOneWithoutActionsDoesNotCountAsARepeat() {
        val repeatGuard = RepeatGuard()
        repeatGuard.shouldSkip("tap #5")
        repeatGuard.finishTurn(screenChanged = false)
        // Only speech: neither repeats nor resets.
        assertEquals(RepeatGuard.TurnVerdict.Fine, repeatGuard.finishTurn(screenChanged = false))
        repeatGuard.shouldSkip("tap #6")
        assertEquals(RepeatGuard.TurnVerdict.Fine, repeatGuard.finishTurn(screenChanged = false))
        // The same key twice inside one turn (a calculator's "11") is fine.
        assertFalse(repeatGuard.shouldSkip("tap #2"))
        assertFalse(repeatGuard.shouldSkip("tap #2"))
        assertEquals(RepeatGuard.TurnVerdict.Fine, repeatGuard.finishTurn(screenChanged = true))
    }

    @Test
    fun typedTextIsCheckedForWhatTheFieldReallyShows() {
        assertTrue(TypedTextCheck.fieldShows("Lofi Beats", "lofi beats"))
        assertTrue(TypedTextCheck.fieldShows("+1 555-0100", "15550100"))
        assertFalse(TypedTextCheck.fieldShows("", "lofi beats"))
        assertFalse(TypedTextCheck.fieldShows(null, "lofi"))
        assertFalse(TypedTextCheck.fieldShows("Search YouTube", "lofi"))
        assertTrue(TypedTextCheck.fieldShows("?!", "?!"))
    }

    private companion object {
        const val WHITE = 0xFFFFFFFF.toInt()
        const val BLACK = 0xFF000000.toInt()
        const val DARK_GREY = 0xFF303030.toInt()
    }
}
