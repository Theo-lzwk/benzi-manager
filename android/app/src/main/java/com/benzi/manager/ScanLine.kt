package com.benzi.manager

/** 两层同心椭圆共用长轴，短轴和移动范围按实际解码框限制。 */
internal class ScanLine(width: Float, height: Float, density: Float) {
    val halfWidth = width * 0.46f
    val glowRadius = minOf(14f * density, height * 0.1f)
    val coreRadius = glowRadius / 9f
    private val inset = minOf(28f * density, minOf(width, height) * 0.25f)
        .coerceAtLeast(glowRadius)
    private val travel = height - 2f * inset

    /** 返回相对框顶的中心位置，进度已由动画插值器平滑处理。 */
    fun centerY(progress: Float) = inset + travel * progress.coerceIn(0f, 1f)

    companion object {
        const val ROUND_TRIP_MS = 5000L
        const val ONE_WAY_MS = ROUND_TRIP_MS / 2

        // 径向色标经椭圆缩放后，亮芯和光晕在左右尖端都完全透明。
        val coreColors = intArrayOf(0xFFBDE5FF.toInt(), 0xFF60A5FA.toInt(), 0x003B82F6)
        val glowColors = intArrayOf(0x993B82F6.toInt(), 0x403B82F6, 0x003B82F6)
    }
}
