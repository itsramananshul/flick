package dev.flick.android

import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * A tiny grey-scale copy of the screen: the average brightness of each cell
 * of a grid. Comparing two of them tells cheaply, on the phone, whether an
 * action visibly did anything, without asking the model.
 */
class ScreenThumbnail(val columns: Int, val rows: Int, private val cellBrightness: IntArray) {

    fun brightnessAt(column: Int, row: Int): Int = cellBrightness[row * columns + column]

    companion object {
        const val DEFAULT_COLUMNS = 36

        /** Averages every pixel into its cell, so even a one-digit change in a big display shows up. */
        fun fromArgbPixels(pixels: IntArray, width: Int, height: Int, columns: Int = DEFAULT_COLUMNS): ScreenThumbnail {
            val rows = maxOf(1, (columns.toDouble() * height / width).roundToInt())
            val brightnessSums = LongArray(columns * rows)
            val pixelCounts = IntArray(columns * rows)
            for (y in 0 until height) {
                val row = minOf(rows - 1, y * rows / height)
                for (x in 0 until width) {
                    val column = minOf(columns - 1, x * columns / width)
                    val pixel = pixels[y * width + x]
                    val red = (pixel shr 16) and 0xFF
                    val green = (pixel shr 8) and 0xFF
                    val blue = pixel and 0xFF
                    val cell = row * columns + column
                    brightnessSums[cell] += ((red * 299 + green * 587 + blue * 114) / 1000).toLong()
                    pixelCounts[cell] += 1
                }
            }
            val cellBrightness = IntArray(columns * rows) { cell ->
                if (pixelCounts[cell] == 0) 0 else (brightnessSums[cell] / pixelCounts[cell]).toInt()
            }
            return ScreenThumbnail(columns, rows, cellBrightness)
        }
    }
}

/** A part of the screen in fractions of its width and height (0..1). */
data class ScreenFraction(val left: Float, val top: Float, val right: Float, val bottom: Float)

data class ScreenDifference(val changedCells: Int, val comparedCells: Int) {
    val isVisible: Boolean get() = changedCells > 0

    /** A new screen, a dialog, a scrolled page: whatever the model planned next was for a screen that's gone. */
    val isLarge: Boolean get() = comparedCells > 0 && changedCells.toFloat() / comparedCells >= LARGE_CHANGE_FRACTION

    companion object {
        const val LARGE_CHANGE_FRACTION = 0.3f
    }
}

object ScreenChange {

    // Per-cell brightness change (0..255) that counts. Identical frames give exactly 0;
    // a digit, a toggle or a highlight in a cell moves it well past this.
    private const val CELL_BRIGHTNESS_THRESHOLD = 6

    /**
     * How much changed between [before] and [after], ignoring [ignoredAreas]
     * (Flick's own bubble, which animates while it works). Thumbnails of
     * different shapes (the phone rotated) count as a complete change.
     */
    fun compare(before: ScreenThumbnail, after: ScreenThumbnail, ignoredAreas: List<ScreenFraction> = emptyList()): ScreenDifference {
        if (before.columns != after.columns || before.rows != after.rows) {
            return ScreenDifference(changedCells = after.columns * after.rows, comparedCells = after.columns * after.rows)
        }
        var changedCells = 0
        var comparedCells = 0
        for (row in 0 until after.rows) {
            for (column in 0 until after.columns) {
                if (isIgnored(column, row, after, ignoredAreas)) continue
                comparedCells += 1
                if (abs(before.brightnessAt(column, row) - after.brightnessAt(column, row)) >= CELL_BRIGHTNESS_THRESHOLD) {
                    changedCells += 1
                }
            }
        }
        return ScreenDifference(changedCells, comparedCells)
    }

    private fun isIgnored(column: Int, row: Int, thumbnail: ScreenThumbnail, ignoredAreas: List<ScreenFraction>): Boolean {
        val cellLeft = column.toFloat() / thumbnail.columns
        val cellRight = (column + 1).toFloat() / thumbnail.columns
        val cellTop = row.toFloat() / thumbnail.rows
        val cellBottom = (row + 1).toFloat() / thumbnail.rows
        return ignoredAreas.any { area ->
            cellLeft < area.right && area.left < cellRight && cellTop < area.bottom && area.top < cellBottom
        }
    }
}

/**
 * Stops Flick from going round in circles, like Freefall's repeat guard
 * (src/freefall/brain/loop.py, _repeats): when a turn does exactly what the
 * turn before it did and the screen didn't change, the model is warned; a
 * third identical attempt is skipped, and a turn that only repeats itself
 * means Flick is stuck. Doing the same thing while the screen keeps changing
 * (scrolling down a long page, tapping "next" through a setup) is progress.
 */
class RepeatGuard {

    sealed interface TurnVerdict {
        data object Fine : TurnVerdict

        /** The turn repeated the previous one without effect; tell the model. */
        data class Repeated(val actions: List<String>) : TurnVerdict

        /** Every action of the turn was a skipped repeat. */
        data class Stuck(val actions: List<String>) : TurnVerdict
    }

    private var previousTurnActions: List<String> = emptyList()
    private val currentTurnActions = mutableListOf<String>()
    private val skippedActions = mutableListOf<String>()
    private var repeatStreak = 0

    /** Records [action] (as written) for this turn; true when it must not run. */
    fun shouldSkip(action: String): Boolean {
        val actionIndex = currentTurnActions.size
        currentTurnActions += action
        val isRepeatAgain = repeatStreak >= 1 && currentTurnActions == previousTurnActions.take(actionIndex + 1)
        if (isRepeatAgain) skippedActions += action
        return isRepeatAgain
    }

    /** Closes the turn. [screenChanged] is whether any of its actions visibly changed the screen. */
    fun finishTurn(screenChanged: Boolean): TurnVerdict {
        val turnActions = currentTurnActions.toList()
        val turnSkippedActions = skippedActions.toList()
        currentTurnActions.clear()
        skippedActions.clear()
        // A turn without actions (only speech or a point) neither repeats nor resets.
        if (turnActions.isEmpty()) return TurnVerdict.Fine

        repeatStreak = if (turnActions == previousTurnActions && !screenChanged) repeatStreak + 1 else 0
        previousTurnActions = turnActions
        return when {
            turnSkippedActions.size == turnActions.size -> TurnVerdict.Stuck(turnActions)
            repeatStreak == 1 -> TurnVerdict.Repeated(turnActions)
            else -> TurnVerdict.Fine
        }
    }
}
