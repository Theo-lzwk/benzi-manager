package com.benzi.manager

import android.app.Activity
import android.app.Dialog
import android.graphics.drawable.ColorDrawable
import android.view.Window
import android.view.WindowManager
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
        setTextColor(getColor(if (primary) R.color.button_text else R.color.primary_text))
        backgroundTintList = null
        stateListAnimator = null
        val shape = rounded(if (primary) getColor(R.color.button_fill) else Color.TRANSPARENT, 24)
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

internal fun Context.card(title: String, content: LinearLayout.() -> Unit) =
    LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = rounded(getColor(R.color.card_surface), 20)
        setPadding(dp(22), dp(24), dp(22), dp(20))
        append(label(title, 21f).apply { setTypeface(typeface, Typeface.BOLD) })
        content()
    }

internal fun Activity.cardDialog(title: String, content: LinearLayout.(Dialog) -> Unit): Dialog {
    val dialog = Dialog(this)
    dialog.requestWindowFeature(Window.FEATURE_NO_TITLE)
    dialog.setContentView(ScrollView(this).apply {
        addView(card(title) { content(dialog) })
    })
    dialog.window?.apply {
        setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
        addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND)
        setDimAmount(0.42f)
        setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
    }
    dialog.setCanceledOnTouchOutside(true)
    dialog.show()
    dialog.window?.setLayout(minOf(dp(420), (resources.displayMetrics.widthPixels - dp(40)).coerceAtLeast(dp(1))), WRAP_CONTENT)
    return dialog
}

internal fun Context.deleteAction(click: () -> Unit) = action("删除", click = click).apply {
    setTextColor(getColor(R.color.error_text))
    background = RippleDrawable(ColorStateList.valueOf(0x33808080),
        rounded(Color.TRANSPARENT, 24).apply { setStroke(dp(1), getColor(R.color.error_text)) }, null)
}
