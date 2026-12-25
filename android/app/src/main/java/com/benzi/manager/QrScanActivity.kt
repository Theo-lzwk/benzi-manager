package com.benzi.manager

import android.animation.ValueAnimator
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.RectF
import android.graphics.Shader
import android.os.Build
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowManager.LayoutParams
import android.view.animation.AccelerateDecelerateInterpolator
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.WindowCompat
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.CaptureManager
import com.journeyapps.barcodescanner.DecoratedBarcodeView
import com.journeyapps.barcodescanner.ScanOptions
import com.journeyapps.barcodescanner.Size
import com.journeyapps.barcodescanner.camera.CenterCropStrategy

internal fun qrOptions() = ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE)
    .setCaptureActivity(QrScanActivity::class.java)
    .setOrientationLocked(false)
    .setBeepEnabled(false)

class QrScanActivity : AppCompatActivity() {
    private lateinit var scanner: DecoratedBarcodeView
    private lateinit var capture: CaptureManager
    private lateinit var scanMask: ScanMask

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (Build.VERSION.SDK_INT >= 28) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= 30)
                    LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                else LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
        scanner = DecoratedBarcodeView(this).apply {
            viewFinder.visibility = View.GONE
            statusView?.visibility = View.GONE
            barcodeView.setPreviewScalingStrategy(CenterCropStrategy())
            barcodeView.setMarginFraction(0.08)
        }

        val bar = LinearLayout(this).apply {
            background = rounded(0x99000000.toInt(), 24)
            gravity = Gravity.CENTER_VERTICAL
            addView(control("返回").apply { setOnClickListener { finish() } })
            addView(control("扫码配对").apply { textSize = 18f }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
            addView(control("开灯").apply {
                visibility = if (packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_FLASH))
                    View.VISIBLE else View.INVISIBLE
                contentDescription = "打开手电筒"
                setOnClickListener {
                    isSelected = !isSelected
                    if (isSelected) scanner.setTorchOn() else scanner.setTorchOff()
                    text = if (isSelected) "关灯" else "开灯"
                    contentDescription = if (isSelected) "关闭手电筒" else "打开手电筒"
                }
            })
        }
        val hint = control("对准电脑端「跨端访问」中的配对二维码").apply {
            textSize = 14f
            background = rounded(0x99000000.toInt(), 24)
        }
        val controls = FrameLayout(this).apply {
            safeInsets()
            addView(bar, FrameLayout.LayoutParams(-1, WRAP_CONTENT, Gravity.TOP).apply {
                setMargins(dp(12), dp(8), dp(12), 0)
            })
            addView(hint, FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT,
                Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply {
                setMargins(dp(12), 0, dp(12), dp(8))
            })
        }
        var viewportWidth = 0
        var viewportHeight = 0
        var frameSide = 0
        controls.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
            val width = scanner.width
            val height = scanner.height
            if (width <= 0 || height <= 0) return@addOnLayoutChangeListener
            val side = scanFrameSide(width, height, controls.paddingLeft, controls.paddingRight,
                bar.bottom, height - hint.top, dp(8))
            if (width == viewportWidth && height == viewportHeight && side == frameSide) {
                return@addOnLayoutChangeListener
            }
            val hadViewport = viewportWidth > 0 && viewportHeight > 0
            viewportWidth = width
            viewportHeight = height
            frameSide = side
            scanner.barcodeView.framingRectSize = if (side > 0) Size(side, side) else null
            // 同方向展开或安全区变化时，按新视口和实际解码框配置相机。
            if (hadViewport && !isFinishing && scanner.barcodeView.cameraInstance != null) {
                scanner.pause()
                scanner.resume()
            }
        }
        scanMask = ScanMask(this, scanner.barcodeView)
        setContentView(FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
            addView(scanner)
            addView(scanMask)
            addView(controls)
        })
        capture = CaptureManager(this, scanner)
        capture.initializeFromIntent(intent, state)
        capture.decode()
    }

    private fun control(label: String) = TextView(this).apply {
        text = label
        textSize = 16f
        gravity = Gravity.CENTER
        minHeight = dp(48)
        setPadding(dp(14), dp(6), dp(14), dp(6))
        setTextColor(Color.WHITE)
    }

    override fun onResume() {
        super.onResume()
        capture.onResume()
        scanMask.setResumed(true)
    }

    override fun onPause() {
        scanMask.setResumed(false)
        capture.onPause()
        super.onPause()
    }

    override fun onDestroy() {
        scanMask.setResumed(false)
        capture.onDestroy()
        super.onDestroy()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        capture.onSaveInstanceState(outState)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        capture.onRequestPermissionsResult(requestCode, permissions, grantResults)
    }
}

private class ScanMask(context: Context, private val preview: CameraPreview) : View(context), CameraPreview.StateListener {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val mask = Path()
    private val opening = Path()
    private val frame = RectF()
    private val radius = context.dp(24).toFloat()
    private val core = gradientPaint(ScanLine.coreColors)
    private val glow = gradientPaint(ScanLine.glowColors)
    private var line: ScanLine? = null
    private var animator: ValueAnimator? = null
    private var resumed = false
    private var visible = false
    private var progress = 0f

    init {
        preview.addStateListener(this)
    }

    private fun gradientPaint(colors: IntArray) = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        shader = RadialGradient(0f, 0f, 1f, colors, null, Shader.TileMode.CLAMP)
    }

    fun setResumed(value: Boolean) {
        resumed = value
        updateScan()
    }

    override fun onVisibilityAggregated(isVisible: Boolean) {
        super.onVisibilityAggregated(isVisible)
        visible = isVisible
        updateScan()
    }

    override fun onDetachedFromWindow() {
        visible = false
        stopScan()
        super.onDetachedFromWindow()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        updateScan()
    }

    override fun previewSized() = updateScan()
    override fun previewStarted() = updateScan()
    override fun previewStopped() = stopScan()
    override fun cameraError(error: Exception) = stopScan()
    override fun cameraClosed() = updateScan()

    private fun stopScan() {
        animator?.removeAllUpdateListeners()
        animator?.cancel()
        animator = null
        line = null
        invalidate()
    }

    private fun updateScan() {
        val rect = preview.framingRect
        if (!resumed || !visible || width <= 0 || height <= 0 ||
            !preview.isPreviewActive || rect == null || rect.isEmpty
        ) {
            stopScan()
            return
        }
        frame.set(rect)
        opening.rewind()
        opening.addRoundRect(frame, radius, radius, Path.Direction.CW)
        mask.rewind()
        mask.fillType = Path.FillType.EVEN_ODD
        mask.addRect(0f, 0f, width.toFloat(), height.toFloat(), Path.Direction.CW)
        mask.addPath(opening)
        line = ScanLine(frame.width(), frame.height(), resources.displayMetrics.density)
        invalidate()
        if (animator != null) return
        animator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = ScanLine.ONE_WAY_MS
            repeatMode = ValueAnimator.REVERSE
            repeatCount = ValueAnimator.INFINITE
            interpolator = AccelerateDecelerateInterpolator()
            addUpdateListener {
                progress = it.animatedFraction
                invalidate()
            }
            start()
        }
    }

    private fun drawLayer(canvas: Canvas, halfWidth: Float, radius: Float, layer: Paint) {
        canvas.save()
        canvas.scale(halfWidth, radius)
        canvas.drawCircle(0f, 0f, 1f, layer)
        canvas.restore()
    }

    override fun onDraw(canvas: Canvas) {
        val scan = line ?: return
        paint.style = Paint.Style.FILL
        paint.color = 0x66000000
        canvas.drawPath(mask, paint)
        canvas.save()
        canvas.clipPath(opening)
        canvas.translate(frame.centerX(), frame.top + scan.centerY(progress))
        drawLayer(canvas, scan.halfWidth, scan.glowRadius, glow)
        drawLayer(canvas, scan.halfWidth, scan.coreRadius, core)
        canvas.restore()
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = context.dp(3).toFloat()
        paint.color = Color.WHITE
        canvas.drawRoundRect(frame, radius, radius, paint)
    }
}
