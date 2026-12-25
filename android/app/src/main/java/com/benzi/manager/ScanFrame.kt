package com.benzi.manager

/** 计算与相机视口同中心的正方形解码框边长（物理像素）。 */
internal fun scanFrameSide(
    width: Int, height: Int, leftInset: Int, rightInset: Int,
    topOccupied: Int, bottomOccupied: Int, gap: Int
): Int = minOf(
    (minOf(width, height) * 0.8f).toInt(),
    width - 2 * (maxOf(leftInset, rightInset) + gap),
    height - 2 * (maxOf(topOccupied, bottomOccupied) + gap)
).coerceAtLeast(0)
