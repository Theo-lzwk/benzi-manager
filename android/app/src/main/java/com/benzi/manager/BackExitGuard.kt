package com.benzi.manager

internal class BackExitGuard {
    enum class Action { CONSUMED, PROMPT, EXIT }

    private var firstPress: Long? = null

    fun press(nowMs: Long, consumed: Boolean?): Action {
        val first = firstPress
        firstPress = null
        // 脚本异常或结果缺失时，无法确认页面已在顶层。
        if (consumed != false) return Action.CONSUMED
        if (first != null && nowMs - first in 0L..2000L) return Action.EXIT
        firstPress = nowMs
        return Action.PROMPT
    }
}
