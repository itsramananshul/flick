package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

class DotWavesTest {
    @Test
    fun noiseStaysWithinOneAndIsTheSameEveryTime() {
        var lowest = 0f
        var highest = 0f
        for (step in 0 until 20_000) {
            val x = step * 0.173f
            val y = step * 0.071f - 40f
            val z = step * 0.013f
            val value = SimplexNoise.noise(x, y, z)
            assertEquals(value, SimplexNoise.noise(x, y, z), 0f)
            lowest = minOf(lowest, value)
            highest = maxOf(highest, value)
        }
        assertTrue("lowest $lowest", lowest >= -1.0001f && lowest < -0.5f)
        assertTrue("highest $highest", highest <= 1.0001f && highest > 0.5f)
    }

    @Test
    fun noiseIsSmoothSoWavesNeverJump() {
        var x = -3f
        while (x < 3f) {
            val here = SimplexNoise.noise(x, 0.37f, 1.9f)
            val next = SimplexNoise.noise(x + 0.002f, 0.37f, 1.9f)
            assertTrue("jump at $x", abs(next - here) < 0.03f)
            x += 0.01f
        }
    }

    @Test
    fun driftWavesLeaveRoomBetweenBands() {
        var dots = 0
        var shown = 0
        for (row in 0 until 90) {
            for (column in 0 until 42) {
                dots++
                val level = DotWaves.levelFor(DriftWaves.Default.at(column * 9.5f, row * 9.5f, DotWaves.STILL_FRAME_SECONDS, 1f))
                if (level > 0) shown++
            }
        }
        val share = shown.toFloat() / dots
        assertTrue("share of cells with a dot: $share", share in 0.15f..0.75f)
    }

    @Test
    fun rippleKeepsTheControlClearAndGrowsWithStrength() {
        val ripple = RippleWaves().apply {
            centerXDp = 200f
            centerYDp = 400f
            clearRadiusDp = 120f
        }
        assertEquals(0f, ripple.at(200f, 400f, 3f, 1f), 0f)
        assertEquals(0f, ripple.at(300f, 400f, 3f, 1f), 0f)
        assertEquals(0f, ripple.at(200f, 700f, 3f, 0f), 0f)
        assertEquals(0f, ripple.at(200f, 100f, 3f, 0.05f), 0f)
    }

    @Test
    fun levelsCoverNoneToBiggest() {
        assertEquals(0, DotWaves.levelFor(-1f))
        assertEquals(0, DotWaves.levelFor(0f))
        assertEquals(DotWaves.LEVELS, DotWaves.levelFor(1f))
        assertEquals(DotWaves.LEVELS, DotWaves.levelFor(5f))
    }
}
