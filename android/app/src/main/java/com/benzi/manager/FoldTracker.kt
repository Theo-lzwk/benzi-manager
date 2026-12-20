package com.benzi.manager

import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker
import kotlinx.coroutines.launch

internal class FoldTracker(private val activity: AppCompatActivity) {
    private var feature: FoldingFeature? = null

    fun current(): FoldState {
        val config = activity.resources.configuration
        val hinge = when (feature?.orientation) {
            FoldingFeature.Orientation.VERTICAL -> Hinge.VERTICAL
            FoldingFeature.Orientation.HORIZONTAL -> Hinge.HORIZONTAL
            else -> Hinge.NONE
        }
        return computeFoldState(config.screenWidthDp, config.screenHeightDp,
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
