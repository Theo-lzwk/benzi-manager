package com.benzi.manager

import org.junit.Assert.*
import org.junit.Test

class FoldStateTest {
    @Test fun fallback() {
        assertEquals("folded", computeFoldState(390, 800, 390).posture)
        assertEquals("flat", computeFoldState(800, 800, 600).posture)
        assertEquals("none", computeFoldState(800, 800, 600).hingeOrientation)
    }

    @Test fun horizontalFlat() {
        val state = computeFoldState(500, 900, 500, Hinge.HORIZONTAL, false, 500)
        assertEquals("horizontal", state.hingeOrientation)
        assertEquals(0, state.hingeWidthPx)
        assertEquals("flat", state.posture)
    }

    @Test fun verticalHalfOpened() {
        val state = computeFoldState(750, 900, 700, Hinge.VERTICAL, true, 8)
        assertEquals("""{"posture":"half_opened","hingeWidthPx":8,"hingeOrientation":"vertical","viewportWidthDp":750,"viewportHeightDp":900,"orientation":"portrait"}""",
            state.json())
    }

    @Test fun rotateViewport() {
        val portrait = computeFoldState(720, 940, 720)
        val landscape = computeFoldState(940, 720, 720)
        assertEquals("portrait", portrait.orientation)
        assertEquals("landscape", landscape.orientation)
        assertEquals(940, landscape.viewportWidthDp)
        assertEquals(720, landscape.viewportHeightDp)
        assertEquals(portrait.viewportWidthDp, landscape.viewportHeightDp)
        assertEquals(portrait.viewportHeightDp, landscape.viewportWidthDp)
        assertTrue(landscape.json().contains(""""orientation":"landscape""""))
    }
}
