package com.benzi.manager

import android.view.View
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

internal class FoldTracker(private val activity: AppCompatActivity, private val viewport: View) {
    private var feature: FoldingFeature? = null

    fun current(): FoldState {
        val config = activity.resources.configuration
        val density = viewport.resources.displayMetrics.density
        // 边到边布局中实际 WebView 尺寸可能与配置的可用屏幕尺寸不同。
        val widthDp = (viewport.width / density).roundToInt().takeIf { it > 0 } ?: config.screenWidthDp
        val heightDp = (viewport.height / density).roundToInt().takeIf { it > 0 } ?: config.screenHeightDp
        val hinge = when (feature?.orientation) {
            FoldingFeature.Orientation.VERTICAL -> Hinge.VERTICAL
            FoldingFeature.Orientation.HORIZONTAL -> Hinge.HORIZONTAL
            else -> Hinge.NONE
        }
        return computeFoldState(widthDp, heightDp,
            config.smallestScreenWidthDp, hinge,
            feature?.state == FoldingFeature.State.HALF_OPENED, feature?.bounds?.width() ?: 0)
    }

    fun start(onChange: () -> Unit) {
        activity.lifecycleScope.launch {
            activity.repeatOnLifecycle(Lifecycle.State.STARTED) {
                WindowInfoTracker.getOrCreate(activity).windowLayoutInfo(activity).collect { info ->
                    feature = info.displayFeatures.filterIsInstance<FoldingFeature>().firstOrNull()
                    onChange()
                }
            }
        }
    }
}
