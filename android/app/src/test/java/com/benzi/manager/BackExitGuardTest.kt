package com.benzi.manager

import com.benzi.manager.BackExitGuard.Action
import org.junit.Assert.assertEquals
import org.junit.Test

class BackExitGuardTest {
    private val guard = BackExitGuard()

    @Test fun secondPressWithinTwoSecondsExits() {
        assertEquals(Action.PROMPT, guard.press(0, false))
        assertEquals(Action.EXIT, guard.press(100, false))
        assertEquals(Action.PROMPT, guard.press(200, false))
        assertEquals(Action.EXIT, guard.press(2200, false))
    }

    @Test fun expiredPressStartsNewWindow() {
        assertEquals(Action.PROMPT, guard.press(50, false))
        assertEquals(Action.PROMPT, guard.press(2051, false))
        assertEquals(Action.EXIT, guard.press(2100, false))
    }

    @Test fun consumedBackClearsPendingExit() {
        assertEquals(Action.CONSUMED, guard.press(1, true))
        assertEquals(Action.PROMPT, guard.press(2, false))
        assertEquals(Action.CONSUMED, guard.press(3, true))
        assertEquals(Action.PROMPT, guard.press(4, false))
    }

    @Test fun unknownPageResultClearsPendingExit() {
        assertEquals(Action.PROMPT, guard.press(10, false))
        assertEquals(Action.CONSUMED, guard.press(20, null))
        assertEquals(Action.PROMPT, guard.press(30, false))
    }
}
