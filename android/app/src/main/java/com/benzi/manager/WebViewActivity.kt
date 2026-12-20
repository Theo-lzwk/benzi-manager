package com.benzi.manager

import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.os.Build
import android.os.Bundle
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager.LayoutParams
import android.webkit.*
import android.widget.*
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.journeyapps.barcodescanner.ScanContract
import org.json.JSONObject
import java.util.UUID

class WebViewActivity : AppCompatActivity() {
    private val store by lazy { ServerStore(this) }
    private val tracker by lazy { FoldTracker(this) }
    private val bridge by lazy { BenziBridge(this, tracker.current()) }
    private lateinit var web: WebView
    private lateinit var offline: LinearLayout
    private lateinit var base: String
    private lateinit var entry: String
    private var fullScreen = false
    internal var volumePageTurnEnabled = false
    private var scanDocument: String? = null
    private val timeout = Runnable { fail() }
    private val scanner = registerForActivityResult(ScanContract()) { result ->
        val current = scanDocument == bridge.document
        scanDocument = null
        if (current && trusted()) result.contents?.let {
            event("qrResult", JSONObject().put("raw", it).toString())
        }
    }

    internal fun trusted() = !isFinishing && !isDestroyed && offline.visibility == View.GONE &&
        OriginGuard.allows(web.url, base) && store.read().entries.any { it.baseUrl == base }

    internal fun saveCurrent(url: String, name: String) {
        if (PairingParser.parse(url)?.baseUrl == base) store.update { save(base, name) }
    }

    internal fun scan() {
        if (scanDocument != null) return
        scanDocument = bridge.document
        scanner.launch(qrOptions())
    }

    internal fun manage() {
        startActivity(Intent(this, ServerListActivity::class.java).putExtra("manage", true))
        finish()
    }

    @Suppress("SetJavaScriptEnabled", "DEPRECATION")
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        base = intent.getStringExtra("base").orEmpty()
        entry = intent.getStringExtra("url").orEmpty()
        if (!OriginGuard.allows(entry, base) || store.read().entries.none { it.baseUrl == base }) {
            manage()
            return
        }
        WindowCompat.setDecorFitsSystemWindows(window, false)
        web = WebView(this)
        web.settings.apply {
            allowFileAccess = false
            allowContentAccess = false
            allowFileAccessFromFileURLs = false
            allowUniversalAccessFromFileURLs = false
            javaScriptEnabled = true
            domStorageEnabled = true
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        }
        CookieManager.getInstance().apply {
            setAcceptCookie(true)
            setAcceptThirdPartyCookies(web, false)
        }
        web.addJavascriptInterface(bridge, "__BenziAndroidBridge")
        web.webViewClient = Client()
        offline = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = android.view.Gravity.CENTER
            visibility = View.GONE
            addView(TextView(context).apply { text = "无法连接服务器，请检查网络或电脑端服务。" })
            addView(Button(context).apply { text = "重试"; setOnClickListener { connect() } })
            addView(Button(context).apply { text = "切换服务器"; setOnClickListener { manage() } })
        }
        setContentView(FrameLayout(this).apply {
            safeInsets { fullScreen }
            addView(web)
            addView(offline)
        })
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (offline.visibility == View.VISIBLE) manage()
                else if (web.canGoBack()) web.goBack() else finish()
            }
        })
        tracker.start { sendFold() }
        connect()
    }

    private fun connect() {
        offline.visibility = View.GONE
        web.visibility = View.VISIBLE
        armTimeout()
        web.loadUrl(entry)
    }

    private fun armTimeout() {
        web.removeCallbacks(timeout)
        web.postDelayed(timeout, 20000)
    }

    private fun resetReader() {
        bridge.document = ""
        volumePageTurnEnabled = false
        keepAwake(false)
        immersive(false)
    }

    private fun fail() {
        web.removeCallbacks(timeout)
        offline.visibility = View.VISIBLE
        web.visibility = View.GONE
        resetReader()
        web.stopLoading()
    }

    private inner class Client : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) =
            !OriginGuard.allows(request.url.toString(), base)

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
            if (OriginGuard.allows(request.url.toString(), base)) return null
            return WebResourceResponse("text/plain", "utf-8", 403, "Forbidden", emptyMap(), null)
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            if (!OriginGuard.allows(url, base)) return fail()
            resetReader()
            armTimeout()
            bridge.document = UUID.randomUUID().toString()
            inject()
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (!OriginGuard.allows(url, base) || !trusted()) return
            web.removeCallbacks(timeout)
            entry = "$base/mobile/"
            inject()
            CookieManager.getInstance().flush()
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame) fail()
        }

        override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
            if (request.isForMainFrame) fail()
        }
    }

    private fun inject() {
        if (trusted()) {
            bridge.fold = tracker.current()
            web.evaluateJavascript(bridge.script(base), null)
        }
    }

    private fun event(name: String, detail: String) {
        if (trusted()) web.evaluateJavascript(
            """if (window === window.top && window.location.origin === ${JSONObject.quote(base)}) {
                window.dispatchEvent(new CustomEvent("benzi:$name", {detail: $detail}));
            }""", null)
    }

    private fun sendFold() {
        bridge.fold = tracker.current()
        event("foldState", bridge.fold.json())
    }

    override fun onConfigurationChanged(config: Configuration) {
        super.onConfigurationChanged(config)
        if (::web.isInitialized) sendFold()
    }

    internal fun immersive(enabled: Boolean) {
        fullScreen = enabled
        if (Build.VERSION.SDK_INT >= 28) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = if (enabled) LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                    else LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
            }
        }
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (enabled) controller.hide(WindowInsetsCompat.Type.systemBars())
        else controller.show(WindowInsetsCompat.Type.systemBars())
        window.decorView.requestApplyInsets()
    }

    internal fun keepAwake(enabled: Boolean) {
        if (enabled) window.addFlags(LayoutParams.FLAG_KEEP_SCREEN_ON)
        else window.clearFlags(LayoutParams.FLAG_KEEP_SCREEN_ON)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (volumePageTurnEnabled && trusted()) {
            val direction = when (event.keyCode) {
                KeyEvent.KEYCODE_VOLUME_UP -> "up"
                KeyEvent.KEYCODE_VOLUME_DOWN -> "down"
                else -> return super.dispatchKeyEvent(event)
            }
            if (event.action == KeyEvent.ACTION_DOWN) this.event("volumeKey", """{"direction":"$direction"}""")
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onDestroy() {
        if (::web.isInitialized) {
            web.removeCallbacks(timeout)
            (web.parent as? FrameLayout)?.removeView(web)
            web.destroy()
        }
        super.onDestroy()
    }
}
