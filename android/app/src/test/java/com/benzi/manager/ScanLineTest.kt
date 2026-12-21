package com.benzi.manager

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ScanLineTest {
    @Test fun reverseAnimationTakes3600MillisPerRoundTrip() {
        assertEquals(3600L, ScanLine.ONE_WAY_MS * 2)
    }

    @Test fun clampsProgressAndCentersTravel() {
        val line = ScanLine(640f, 640f, 2f)
        assertEquals(56f, line.centerY(-1f), 0f)
        assertEquals(56f, line.centerY(0f), 0f)
        assertEquals(320f, line.centerY(0.5f), 0f)
        assertEquals(584f, line.centerY(1f), 0f)
        assertEquals(584f, line.centerY(2f), 0f)
    }

    @Test fun glowStaysInsideEvenOnTinyFrames() {
        val frames = listOf(0f to 0f, 1f to 1f, 32f to 32f, 480f to 480f,
            1500f to 1500f, 32f to 480f, 480f to 32f)
        for ((width, height) in frames) {
            val line = ScanLine(width, height, 3f)
            assertTrue(line.halfWidth in 0f..width / 2f)
            assertTrue(line.coreRadius in 0f..line.glowRadius)
            assertTrue(line.centerY(0f) >= line.glowRadius)
            assertTrue(line.centerY(1f) + line.glowRadius <= height)
            assertEquals(height / 2f, line.centerY(0.5f), 0.001f)
        }
    }

    @Test fun narrowBrightCoreAndSoftGlowFadeToTransparentTips() {
        val line = ScanLine(500f, 500f, 1f)
        assertEquals(230f, line.halfWidth, 0.001f)
        assertTrue(line.coreRadius > 0f && line.coreRadius < line.glowRadius)
        fun alpha(color: Int) = color ushr 24
        assertEquals(255, alpha(ScanLine.coreColors.first()))
        assertTrue(alpha(ScanLine.glowColors.first()) in 1..254)
        for (colors in listOf(ScanLine.coreColors, ScanLine.glowColors)) {
            assertTrue(alpha(colors[0]) >= alpha(colors[1]))
            assertTrue(alpha(colors[1]) > 0)
            assertEquals(0, alpha(colors.last()))
        }
    }
}
