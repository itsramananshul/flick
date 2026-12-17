package dev.flick.android

import android.graphics.Canvas
import android.graphics.Paint
import android.provider.Settings
import androidx.compose.foundation.layout.Spacer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.FloatState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.sqrt

/**
 * The onboarding page: ink halftone dots on paper, swelling and fading in slow rolling waves
 * (brand/DESIGN.md, "Setup and the app"; reference brand/refs/setup-dot-waves.png).
 */
@Composable
internal fun DotWaveBackground(modifier: Modifier = Modifier) {
    val clock = rememberWaveClock()
    DotWaveField(
        clock = clock,
        intensity = DriftWaves.Default,
        dotColor = DotWaves.Ink,
        lightestAlpha = 0.25f,
        darkestAlpha = 0.70f,
        modifier = modifier,
    )
}

/**
 * Seconds for the dot waves. They advance about 30 times a second, only while [isRunning] and the
 * screen is resumed, and never when the phone's animations are off (reduce motion): then the waves
 * hold one still frame.
 */
@Composable
internal fun rememberWaveClock(isRunning: Boolean = true): FloatState {
    val seconds = remember { mutableFloatStateOf(DotWaves.STILL_FRAME_SECONDS) }
    val context = LocalContext.current
    val motionIsAllowed = remember(context) {
        Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f
    }
    val lifecycleOwner = LocalLifecycleOwner.current
    LaunchedEffect(lifecycleOwner, isRunning, motionIsAllowed) {
        if (!isRunning || !motionIsAllowed) return@LaunchedEffect
        lifecycleOwner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            var previousFrameNanos = withFrameNanos { it }
            while (true) {
                // Sleep most of a frame first, so a 60 or 120 Hz screen still only draws ~30 times a second.
                delay(DotWaves.FRAME_SLEEP_MS)
                val frameNanos = withFrameNanos { it }
                val elapsedSeconds = (frameNanos - previousFrameNanos) / 1_000_000_000f
                seconds.floatValue += elapsedSeconds.coerceIn(0f, DotWaves.LONGEST_STEP_SECONDS)
                previousFrameNanos = frameNanos
            }
        }
    }
    return seconds
}

/**
 * A full-size field of dots on a fixed grid. Each dot's size and darkness come from [intensity]
 * at the current [clock] time. Draws in its own layer, so a tick redraws only the dots, and
 * reuses its buffers, so a tick allocates nothing.
 */
@Composable
internal fun DotWaveField(
    clock: FloatState,
    intensity: DotIntensity,
    dotColor: Color,
    lightestAlpha: Float,
    darkestAlpha: Float,
    modifier: Modifier = Modifier,
    strength: () -> Float = { 1f },
) {
    val dotGrid = remember { DotGrid() }
    val dotPaint = remember {
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
        }
    }
    val dotArgb = dotColor.toArgb()
    Spacer(
        modifier
            .graphicsLayer {}
            .drawBehind {
                dotGrid.layOut(size.width, size.height, DotWaves.CELL_DP * density, density)
                dotGrid.measure(intensity, clock.floatValue, strength())
                drawIntoCanvas { canvas ->
                    dotGrid.draw(canvas.nativeCanvas, dotPaint, dotArgb, lightestAlpha, darkestAlpha)
                }
            },
    )
}

/** How strongly a dot shows, 0 (none) to 1 (biggest, darkest), at a spot in dp and a time in seconds. */
internal fun interface DotIntensity {
    fun at(xDp: Float, yDp: Float, seconds: Float, strength: Float): Float
}

internal object DotWaves {
    val Ink = Color(0xFF0B0B0C)

    /** Grid cell, like the 8–10 px cells of the reference. */
    const val CELL_DP = 9.5f

    /** Dot sizes are drawn in this many steps, one batch each. */
    const val LEVELS = 16

    /** The biggest dot's radius as a share of the cell, leaving a hairline gap like the reference. */
    const val BIGGEST_RADIUS_IN_CELLS = 0.42f

    /** The frame shown when motion is off, and where the waves start. */
    const val STILL_FRAME_SECONDS = 41f

    const val FRAME_SLEEP_MS = 24L
    const val LONGEST_STEP_SECONDS = 0.1f

    fun levelFor(intensity: Float): Int = (intensity.coerceIn(0f, 1f) * LEVELS + 0.5f).toInt()
}

/**
 * The onboarding waves: abs(simplex noise) turned into ridges, so dots gather in soft bands
 * along the noise's zero lines and fade between them, and the bands roll slowly across the page.
 */
internal class DriftWaves(
    private val waveSizeDp: Float = 320f,
    private val evolveSpeed: Float = 0.075f,
    private val driftSpeed: Float = 0.028f,
    private val gamma: Int = 2,
    private val cutoff: Float = 0.45f,
) : DotIntensity {
    override fun at(xDp: Float, yDp: Float, seconds: Float, strength: Float): Float {
        val noise = SimplexNoise.noise(
            xDp / waveSizeDp + seconds * driftSpeed,
            yDp / waveSizeDp - seconds * driftSpeed * 0.6f,
            seconds * evolveSpeed,
        )
        var ridge = 1f - abs(noise)
        var shaped = 1f
        repeat(gamma) { shaped *= ridge }
        ridge = (shaped - cutoff) / (1f - cutoff)
        return ridge.coerceIn(0f, 1f) * strength
    }

    companion object {
        val Default = DriftWaves()
    }
}

/**
 * The home screen's "on" state: rings of dots breathing outward from the control, bent a little
 * by noise so they never look mechanical, fading out toward the edges. [strength] grows the rings
 * out from the control as Flick turns on, and pulls them back in as it turns off.
 */
internal class RippleWaves(
    private val ringSpacingDp: Float = 64f,
    private val ringsPerSecond: Float = 0.22f,
    private val reachDp: Float = 340f,
    private val wobble: Float = 0.18f,
) : DotIntensity {
    var centerXDp = 0f
    var centerYDp = 0f
    var clearRadiusDp = 0f

    override fun at(xDp: Float, yDp: Float, seconds: Float, strength: Float): Float {
        if (strength <= 0f) return 0f
        val dx = xDp - centerXDp
        val dy = yDp - centerYDp
        val outsideDp = sqrt(dx * dx + dy * dy) - clearRadiusDp
        if (outsideDp <= 0f) return 0f
        val revealDp = strength * reachDp * 1.15f
        val reveal = ((revealDp - outsideDp) / REVEAL_EDGE_DP).coerceIn(0f, 1f)
        if (reveal <= 0f) return 0f
        val noise = SimplexNoise.noise(xDp / 150f, yDp / 150f, seconds * 0.05f)
        val phase = outsideDp / ringSpacingDp - seconds * ringsPerSecond + noise * wobble
        val wave = 0.5f + 0.5f * cos(phase * TWO_PI)
        val crest = wave * wave * wave
        val fadeOut = (1f - outsideDp / reachDp).coerceIn(0f, 1f)
        val fadeIn = (outsideDp / FADE_IN_DP).coerceIn(0f, 1f)
        return crest * fadeOut * fadeOut * fadeIn * reveal
    }

    private companion object {
        const val TWO_PI = 6.2831855f
        const val REVEAL_EDGE_DP = 48f
        const val FADE_IN_DP = 28f
    }
}

/** The dot grid and its reusable buffers. */
internal class DotGrid {
    private var laidOutWidth = -1f
    private var laidOutHeight = -1f
    private var laidOutCellPx = -1f
    private var dotCount = 0
    private var pointsPx = FloatArray(0)
    private var pointsDp = FloatArray(0)
    private var dotLevels = ByteArray(0)
    private var sortedPoints = FloatArray(0)
    private val countAtLevel = IntArray(DotWaves.LEVELS + 1)
    private val startAtLevel = IntArray(DotWaves.LEVELS + 1)

    var cellPx = 0f
        private set

    fun layOut(width: Float, height: Float, cellPx: Float, density: Float) {
        if (width == laidOutWidth && height == laidOutHeight && cellPx == laidOutCellPx) return
        laidOutWidth = width
        laidOutHeight = height
        laidOutCellPx = cellPx
        this.cellPx = cellPx
        val columns = ceil(width / cellPx).toInt() + 1
        val rows = ceil(height / cellPx).toInt() + 1
        dotCount = columns * rows
        pointsPx = FloatArray(dotCount * 2)
        pointsDp = FloatArray(dotCount * 2)
        sortedPoints = FloatArray(dotCount * 2)
        dotLevels = ByteArray(dotCount)
        // Centre the grid, so the cut-off dots at the edges match on both sides.
        val startX = (width - (columns - 1) * cellPx) / 2f
        val startY = (height - (rows - 1) * cellPx) / 2f
        var index = 0
        for (row in 0 until rows) {
            for (column in 0 until columns) {
                val x = startX + column * cellPx
                val y = startY + row * cellPx
                pointsPx[index] = x
                pointsPx[index + 1] = y
                pointsDp[index] = x / density
                pointsDp[index + 1] = y / density
                index += 2
            }
        }
    }

    fun measure(intensity: DotIntensity, seconds: Float, strength: Float) {
        for (dot in 0 until dotCount) {
            val level = DotWaves.levelFor(intensity.at(pointsDp[dot * 2], pointsDp[dot * 2 + 1], seconds, strength))
            dotLevels[dot] = level.toByte()
        }
    }

    /** Draws every dot of one size and darkness in one call: at most [DotWaves.LEVELS] calls a frame. */
    fun draw(canvas: Canvas, paint: Paint, argb: Int, lightestAlpha: Float, darkestAlpha: Float) {
        countAtLevel.fill(0)
        for (dot in 0 until dotCount) countAtLevel[dotLevels[dot].toInt()]++
        var start = 0
        for (level in 0..DotWaves.LEVELS) {
            startAtLevel[level] = start
            start += countAtLevel[level]
        }
        for (dot in 0 until dotCount) {
            val level = dotLevels[dot].toInt()
            if (level == 0) continue
            val slot = startAtLevel[level]++
            sortedPoints[slot * 2] = pointsPx[dot * 2]
            sortedPoints[slot * 2 + 1] = pointsPx[dot * 2 + 1]
        }
        val red = (argb shr 16) and 0xFF
        val green = (argb shr 8) and 0xFF
        val blue = argb and 0xFF
        for (level in 1..DotWaves.LEVELS) {
            val count = countAtLevel[level]
            if (count == 0) continue
            val share = level.toFloat() / DotWaves.LEVELS
            val diameterPx = 2f * share * DotWaves.BIGGEST_RADIUS_IN_CELLS * cellPx
            if (diameterPx < MIN_DIAMETER_PX) continue
            val alpha = lightestAlpha + (darkestAlpha - lightestAlpha) * share
            paint.strokeWidth = diameterPx
            paint.color = ((alpha * 255f + 0.5f).toInt() shl 24) or (red shl 16) or (green shl 8) or blue
            // startAtLevel now points past this level's dots.
            val firstSlot = startAtLevel[level] - count
            canvas.drawPoints(sortedPoints, firstSlot * 2, count * 2, paint)
        }
    }

    private companion object {
        const val MIN_DIAMETER_PX = 1.2f
    }
}

/**
 * 3D simplex noise (after Stefan Gustavson's public-domain reference), about -1 to 1.
 * The permutation is a fixed shuffle, so the waves look the same on every launch.
 */
internal object SimplexNoise {
    private val gradients = intArrayOf(
        1, 1, 0, -1, 1, 0, 1, -1, 0, -1, -1, 0,
        1, 0, 1, -1, 0, 1, 1, 0, -1, -1, 0, -1,
        0, 1, 1, 0, -1, 1, 0, 1, -1, 0, -1, -1,
    )
    private val permutation = IntArray(512)
    private val gradientOffset = IntArray(512)

    private const val SKEW = 1f / 3f
    private const val UNSKEW = 1f / 6f

    init {
        val shuffled = IntArray(256) { it }
        val random = java.util.Random(0x5EED_F11CL)
        for (index in 255 downTo 1) {
            val other = random.nextInt(index + 1)
            val kept = shuffled[index]
            shuffled[index] = shuffled[other]
            shuffled[other] = kept
        }
        for (index in 0 until 512) {
            permutation[index] = shuffled[index and 255]
            gradientOffset[index] = (permutation[index] % 12) * 3
        }
    }

    fun noise(x: Float, y: Float, z: Float): Float {
        val skew = (x + y + z) * SKEW
        val i = fastFloor(x + skew)
        val j = fastFloor(y + skew)
        val k = fastFloor(z + skew)
        val unskew = (i + j + k) * UNSKEW
        val x0 = x - (i - unskew)
        val y0 = y - (j - unskew)
        val z0 = z - (k - unskew)

        // Which of the six tetrahedra of the skewed cube this point is in.
        val i1: Int
        val j1: Int
        val k1: Int
        val i2: Int
        val j2: Int
        val k2: Int
        if (x0 >= y0) {
            if (y0 >= z0) {
                i1 = 1; j1 = 0; k1 = 0; i2 = 1; j2 = 1; k2 = 0
            } else if (x0 >= z0) {
                i1 = 1; j1 = 0; k1 = 0; i2 = 1; j2 = 0; k2 = 1
            } else {
                i1 = 0; j1 = 0; k1 = 1; i2 = 1; j2 = 0; k2 = 1
            }
        } else {
            if (y0 < z0) {
                i1 = 0; j1 = 0; k1 = 1; i2 = 0; j2 = 1; k2 = 1
            } else if (x0 < z0) {
                i1 = 0; j1 = 1; k1 = 0; i2 = 0; j2 = 1; k2 = 1
            } else {
                i1 = 0; j1 = 1; k1 = 0; i2 = 1; j2 = 1; k2 = 0
            }
        }

        val x1 = x0 - i1 + UNSKEW
        val y1 = y0 - j1 + UNSKEW
        val z1 = z0 - k1 + UNSKEW
        val x2 = x0 - i2 + 2f * UNSKEW
        val y2 = y0 - j2 + 2f * UNSKEW
        val z2 = z0 - k2 + 2f * UNSKEW
        val x3 = x0 - 1f + 3f * UNSKEW
        val y3 = y0 - 1f + 3f * UNSKEW
        val z3 = z0 - 1f + 3f * UNSKEW

        val ii = i and 255
        val jj = j and 255
        val kk = k and 255
        val g0 = gradientOffset[ii + permutation[jj + permutation[kk]]]
        val g1 = gradientOffset[ii + i1 + permutation[jj + j1 + permutation[kk + k1]]]
        val g2 = gradientOffset[ii + i2 + permutation[jj + j2 + permutation[kk + k2]]]
        val g3 = gradientOffset[ii + 1 + permutation[jj + 1 + permutation[kk + 1]]]

        return 32f * (corner(g0, x0, y0, z0) + corner(g1, x1, y1, z1) + corner(g2, x2, y2, z2) + corner(g3, x3, y3, z3))
    }

    private fun corner(gradient: Int, x: Float, y: Float, z: Float): Float {
        var falloff = 0.6f - x * x - y * y - z * z
        if (falloff < 0f) return 0f
        falloff *= falloff
        return falloff * falloff * (gradients[gradient] * x + gradients[gradient + 1] * y + gradients[gradient + 2] * z)
    }

    private fun fastFloor(value: Float): Int {
        val truncated = value.toInt()
        return if (value < truncated) truncated - 1 else truncated
    }
}
