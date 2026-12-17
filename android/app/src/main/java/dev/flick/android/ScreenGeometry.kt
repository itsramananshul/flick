package dev.flick.android

import kotlin.math.roundToInt

/**
 * An axis-aligned rectangle in whole pixels, right and bottom exclusive like
 * android.graphics.Rect. Its own class so the element table, the safety gate
 * and their tests stay plain Kotlin.
 */
data class PixelBounds(val left: Int, val top: Int, val right: Int, val bottom: Int) {
    val width: Int get() = right - left
    val height: Int get() = bottom - top
    val area: Long get() = if (isEmpty) 0L else width.toLong() * height.toLong()
    val isEmpty: Boolean get() = width <= 0 || height <= 0
    val centerX: Float get() = (left + right) / 2f
    val centerY: Float get() = (top + bottom) / 2f

    fun contains(x: Float, y: Float): Boolean = !isEmpty && x >= left && x < right && y >= top && y < bottom
}

/** A point in real screen pixels, where taps land. */
data class ScreenPoint(val x: Float, val y: Float)

/**
 * The screenshot is the whole display scaled down evenly. This maps between
 * the model's pixels (screenshot space) and real screen pixels, both ways.
 */
data class ScreenGeometry(
    val screenshotWidth: Int,
    val screenshotHeight: Int,
    val screenWidth: Int,
    val screenHeight: Int,
) {
    private val horizontalScale = screenWidth.toDouble() / screenshotWidth
    private val verticalScale = screenHeight.toDouble() / screenshotHeight

    /** A screenshot pixel the model wrote, clamped to the image, in screen pixels. */
    fun toScreen(screenshotX: Double, screenshotY: Double): ScreenPoint = ScreenPoint(
        x = (screenshotX.coerceIn(0.0, screenshotWidth.toDouble()) * horizontalScale).toFloat(),
        y = (screenshotY.coerceIn(0.0, screenshotHeight.toDouble()) * verticalScale).toFloat(),
    )

    /** Screen bounds as the model sees them in the screenshot. */
    fun toScreenshot(screenBounds: PixelBounds): PixelBounds = PixelBounds(
        left = (screenBounds.left / horizontalScale).roundToInt(),
        top = (screenBounds.top / verticalScale).roundToInt(),
        right = (screenBounds.right / horizontalScale).roundToInt(),
        bottom = (screenBounds.bottom / verticalScale).roundToInt(),
    )
}
