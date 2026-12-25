package com.benzi.manager

import org.junit.Assert.assertEquals
import org.junit.Test

class ScanFrameTest {
    @Test fun portraitUsesMostOfTheWidth() {
        assertEquals(320, scanFrameSide(400, 800, 0, 0, 92, 80, 8))
    }

    @Test fun unfoldedLandscapeAvoidsTheControls() {
        assertEquals(240, scanFrameSide(800, 400, 0, 0, 72, 60, 8))
    }

    @Test fun sideCutoutConstrainsTheCenteredFrame() {
        assertEquals(224, scanFrameSide(400, 600, 80, 0, 50, 50, 8))
        assertEquals(224, scanFrameSide(400, 600, 0, 80, 50, 50, 8))
    }

    @Test fun noSpaceBetweenControlsReturnsZero() {
        assertEquals(0, scanFrameSide(440, 160, 0, 0, 80, 64, 8))
    }
}
