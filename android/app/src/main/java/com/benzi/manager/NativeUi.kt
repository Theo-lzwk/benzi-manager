package com.benzi.manager

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import kotlin.math.roundToInt

internal fun Context.dp(value: Int) = (value * resources.displayMetrics.density).roundToInt()

internal fun Context.rounded(fill: Int, radius: Int) = GradientDrawable().apply {
    setColor(fill)
    cornerRadius = dp(radius).toFloat()
}

internal fun Context.label(value: String, size: Float, color: Int = R.color.primary_text) =
    TextView(this).apply {
        text = value
        textSize = size
        setTextColor(getColor(color))
    }

internal fun Context.action(label: String, primary: Boolean = false, click: () -> Unit) =
    Button(this).apply {
        text = label
        textSize = 16f
        isAllCaps = false
        minHeight = dp(48)
        setPadding(dp(16), dp(10), dp(16), dp(10))
        setTextColor(getColor(if (primary) R.color.on_accent else R.color.app_accent))
        backgroundTintList = null
        stateListAnimator = null
        val shape = rounded(if (primary) getColor(R.color.app_accent) else Color.TRANSPARENT, 24)
        if (!primary) shape.setStroke(dp(1), getColor(R.color.outline))
        background = RippleDrawable(ColorStateList.valueOf(0x33808080), shape, rounded(Color.WHITE, 24))
        setOnClickListener { click() }
    }

internal fun LinearLayout.append(view: View, gap: Int = 0) {
    addView(view, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
        topMargin = context.dp(gap)
    })
}

internal fun Context.serverPage(center: Boolean = false, content: LinearLayout.() -> Unit): ScrollView {
    val column = object : LinearLayout(this) {
        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
            val width = minOf(MeasureSpec.getSize(widthMeasureSpec), context.dp(640))
            super.onMeasure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY), heightMeasureSpec)
        }
    }.apply {
        orientation = LinearLayout.VERTICAL
        setPadding(dp(20), dp(24), dp(20), dp(24))
        content()
    }
    return ScrollView(this).apply {
        safeInsets()
        isFillViewport = true
        setBackgroundColor(getColor(R.color.window_background))
        addView(FrameLayout(context).apply {
            addView(column, FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT,
                if (center) Gravity.CENTER else Gravity.TOP or Gravity.CENTER_HORIZONTAL))
        })
    }
}

internal fun Context.offlinePage(retry: () -> Unit, manage: () -> Unit) = serverPage(true) {
    append(LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = rounded(getColor(R.color.card_surface), 24)
        setPadding(dp(20), dp(24), dp(20), dp(24))
        append(label("无法连接服务器", 22f, R.color.error_text).apply {
            gravity = Gravity.CENTER
            setTypeface(typeface, Typeface.BOLD)
            setCompoundDrawablesWithIntrinsicBounds(0, R.drawable.ic_offline, 0, 0)
            compoundDrawablePadding = dp(12)
        })
        append(label("请检查网络，确认电脑端已开启「跨端访问」。", 15f, R.color.secondary_text)
            .apply { gravity = Gravity.CENTER }, 12)
        append(action("重试", true, retry), 24)
        append(action("切换服务器", click = manage), 12)
    })
}
