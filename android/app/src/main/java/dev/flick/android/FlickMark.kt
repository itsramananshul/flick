package dev.flick.android

import android.graphics.Matrix
import android.graphics.Path
import androidx.core.graphics.PathParser

/**
 * Flick's mark, the "curved sail" cursor from assets/flick-mark.svg, as an
 * Android Path. Drawn filled plus a round-joined stroke of [STROKE_UNITS]
 * (in the mark's own 100-unit box), the same as the logo.
 */
object FlickMark {

    /** The logo's path data in its 100x100 viewBox. The tip is at (24,14). */
    private const val PATH_DATA =
        "M24,14 C50,26 70,40 82,56 C70,56 62,58 56,62 C52,70 48,78 44,88 C36,64 30,40 24,14 Z"

    const val STROKE_UNITS = 6f
    private const val TIP_X = 24f
    private const val TIP_Y = 14f
    /** Height of the mark from tip to tail in units (14 to 88). */
    private const val HEIGHT_UNITS = 74f
    private const val CENTER_X = 53f
    private const val CENTER_Y = 51f

    /**
     * The tilt of the mark's body away from straight down, in degrees. Rotating
     * by this makes the tip point straight up, which is how the on-screen
     * cursor expects its shape before it turns to face its target.
     */
    private const val NATURAL_TILT_DEGREES = 34.4f

    private fun basePath(): Path = PathParser.createPathFromPathData(PATH_DATA)

    /** Scale that makes the mark [heightPixels] tall. */
    fun scaleForHeight(heightPixels: Float): Float = heightPixels / HEIGHT_UNITS

    /** The mark as in the logo, centered on (0,0), [heightPixels] tall. */
    fun centeredPath(heightPixels: Float): Path {
        val scale = scaleForHeight(heightPixels)
        return basePath().apply {
            transform(
                Matrix().apply {
                    setTranslate(-CENTER_X, -CENTER_Y)
                    postScale(scale, scale)
                },
            )
        }
    }

    /** The mark with its tip at (0,0) pointing straight up, [heightPixels] tall. */
    fun tipUpPath(heightPixels: Float): Path {
        val scale = scaleForHeight(heightPixels)
        return basePath().apply {
            transform(
                Matrix().apply {
                    setTranslate(-TIP_X, -TIP_Y)
                    postRotate(NATURAL_TILT_DEGREES)
                    postScale(scale, scale)
                },
            )
        }
    }

    /** The rotation that turns [tipUpPath] back into the logo's own pose. */
    const val LOGO_POSE_ROTATION_DEGREES = -NATURAL_TILT_DEGREES
}
