package com.benzi.manager

internal enum class Hinge { VERTICAL, HORIZONTAL, NONE }

internal data class FoldState(
    val posture: String,
    val hingeWidthPx: Int,
    val hingeOrientation: String,
    val viewportWidthDp: Int,
    val viewportHeightDp: Int
) {
    val orientation get() = if (viewportWidthDp > viewportHeightDp) "landscape" else "portrait"

    fun json() = """{"posture":"$posture","hingeWidthPx":$hingeWidthPx,"hingeOrientation":"$hingeOrientation","viewportWidthDp":$viewportWidthDp,"viewportHeightDp":$viewportHeightDp,"orientation":"$orientation"}"""
}

internal fun computeFoldState(
    width: Int, height: Int, smallest: Int,
    hinge: Hinge = Hinge.NONE, halfOpened: Boolean = false, boundsWidth: Int = 0
): FoldState {
    val posture = when {
        hinge == Hinge.NONE -> if (smallest >= 600) "flat" else "folded"
        halfOpened -> "half_opened"
        else -> "flat"
    }
    return FoldState(posture, if (hinge == Hinge.VERTICAL) boundsWidth else 0,
        hinge.name.lowercase(), width, height)
}
