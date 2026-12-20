package com.benzi.manager

/** 各边以物理像素传入，合并后换算为 WebView 的 CSS 像素。 */
internal data class Edges(val top: Int, val right: Int, val bottom: Int, val left: Int)

internal data class SafeInsets(
    val top: Float, val right: Float, val bottom: Float, val left: Float,
    val statusBarHeight: Float
) {
    companion object {
        fun fromPixels(statusAndCutout: Edges, navigation: Edges, density: Float): SafeInsets {
            require(density.isFinite() && density > 0f)
            return SafeInsets(
                maxOf(statusAndCutout.top, navigation.top) / density,
                maxOf(statusAndCutout.right, navigation.right) / density,
                maxOf(statusAndCutout.bottom, navigation.bottom) / density,
                maxOf(statusAndCutout.left, navigation.left) / density,
                statusAndCutout.top / density
            )
        }
    }

    fun script(quotedOrigin: String) = """
        if (window === window.top && window.location.origin === $quotedOrigin && document.documentElement) {
          const style = document.documentElement.style;
          style.setProperty('--benzi-inset-top', '${top}px');
          style.setProperty('--benzi-inset-right', '${right}px');
          style.setProperty('--benzi-inset-bottom', '${bottom}px');
          style.setProperty('--benzi-inset-left', '${left}px');
          style.setProperty('--benzi-status-bar-height', '${statusBarHeight}px');
        }
    """.trimIndent()
}
