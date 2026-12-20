package com.benzi.manager

import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.Build
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowManager.LayoutParams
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
        setContentView(FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
            addView(scanner)
            addView(ScanMask(context, scanner.barcodeView))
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
    }

    override fun onPause() {
        capture.onPause()
        super.onPause()
    }

    override fun onDestroy() {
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
    private val frame = RectF()

    init {
        preview.addStateListener(this)
    }

    override fun previewSized() = invalidate()
    override fun previewStarted() = invalidate()
    override fun previewStopped() = invalidate()
    override fun cameraError(error: Exception) = invalidate()
    override fun cameraClosed() = invalidate()

    override fun onDraw(canvas: Canvas) {
        if (!preview.isPreviewActive) return
        val actualFrame = preview.framingRect ?: return
        frame.set(actualFrame)
        val radius = context.dp(24).toFloat()
        mask.rewind()
        mask.fillType = Path.FillType.EVEN_ODD
        mask.addRect(0f, 0f, width.toFloat(), height.toFloat(), Path.Direction.CW)
        mask.addRoundRect(frame, radius, radius, Path.Direction.CW)
        paint.style = Paint.Style.FILL
        paint.color = 0x66000000
        canvas.drawPath(mask, paint)
        paint.style = Paint.Style.STROKE
        paint.strokeWidth = context.dp(3).toFloat()
        paint.color = Color.WHITE
        canvas.drawRoundRect(frame, radius, radius, paint)
    }
}
