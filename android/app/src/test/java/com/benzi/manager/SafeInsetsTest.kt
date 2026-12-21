package com.benzi.manager

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SafeInsetsTest {
    @Test fun outerLandscapeKeepsCutoutAndOppositeNavigationBarInCss() {
        val js = SafeInsets.fromPixels(Edges(30, 0, 0, 90), Edges(0, 48, 12, 0), 3f)
            .script("\"https://example.test\"")
        assertTrue(js.contains("'--benzi-inset-top', '10.0px'"))
        assertTrue(js.contains("'--benzi-inset-right', '16.0px'"))
        assertTrue(js.contains("'--benzi-inset-bottom', '4.0px'"))
        assertTrue(js.contains("'--benzi-inset-left', '30.0px'"))
    }

    private val zero = Edges(0, 0, 0, 0)

    @Test fun mergesEachEdgeWithoutAddingOverlaps() {
        val area = SafeInsets.fromPixels(Edges(42, 8, 6, 36), Edges(0, 24, 60, 12), 2.5f)
        assertEquals(SafeInsets(16.8f, 9.6f, 24f, 14.4f, 16.8f), area)
    }

    @Test fun legacyTopExcludesNavigation() {
        val area = SafeInsets.fromPixels(Edges(12, 0, 0, 0), Edges(24, 0, 0, 0), 2f)
        assertEquals(12f, area.top, 0f)
        assertEquals(6f, area.statusBarHeight, 0f)
    }

    @Test fun immersiveRotationClearsPreviousSide() {
        val left = SafeInsets.fromPixels(Edges(0, 0, 0, 80), zero, 4f)
        val right = SafeInsets.fromPixels(Edges(0, 80, 0, 0), zero, 4f)
        assertEquals(SafeInsets(0f, 0f, 0f, 20f, 0f), left)
        assertEquals(SafeInsets(0f, 20f, 0f, 0f, 0f), right)
        assertEquals(SafeInsets(0f, 0f, 0f, 0f, 0f), SafeInsets.fromPixels(zero, zero, 4f))
    }

    @Test fun scriptGuardsOriginAndWritesAllProperties() {
        val js = SafeInsets(1.5f, 2f, 3f, 4f, 1f).script("\"https://example.test\"")
        assertTrue(js.contains("window === window.top && window.location.origin === \"https://example.test\""))
        assertTrue(js.contains("document.documentElement.style"))
        assertTrue(js.contains("'--benzi-inset-top', '1.5px'"))
        assertTrue(js.contains("'--benzi-inset-right', '2.0px'"))
        assertTrue(js.contains("'--benzi-inset-bottom', '3.0px'"))
        assertTrue(js.contains("'--benzi-inset-left', '4.0px'"))
        assertTrue(js.contains("'--benzi-status-bar-height', '1.0px'"))
    }
}
