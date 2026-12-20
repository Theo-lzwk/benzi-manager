package com.benzi.manager

import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager.LayoutParams
import android.webkit.*
import android.widget.*
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.doOnPreDraw
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.journeyapps.barcodescanner.ScanContract
import org.json.JSONObject
import java.util.UUID

class WebViewActivity : AppCompatActivity() {
    private val store by lazy { ServerStore(this) }
    private val tracker by lazy { FoldTracker(this, web) }
    private val bridge by lazy { BenziBridge(this, store.deviceId, tracker.current()) }
    private lateinit var web: WebView
    private lateinit var offline: FrameLayout
    private lateinit var base: String
    private lateinit var entry: String
    private lateinit var cover: ImageView
    private val reveal = Runnable { revealPage() }
    private var revealing = false
    private var safeArea: SafeInsets? = null
    private var pageDark: Boolean? = null
    private var exitGuard = BackExitGuard()
    private var exitToast: Toast? = null
    internal var volumePageTurnEnabled = false
    private var scanDocument: String? = null
    private val timeout = Runnable { fail() }
    private val scanner = registerForActivityResult(ScanContract()) { result ->
        val current = scanDocument != null && scanDocument == bridge.document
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
        fadeTo(Intent(this, ServerListActivity::class.java).putExtra("manage", true))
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
        configureCutout(false)
        web = WebView(this)
        web.setBackgroundColor(getColor(R.color.window_background))
        if (Build.VERSION.SDK_INT >= 29) {
            window.isNavigationBarContrastEnforced = false
            window.isStatusBarContrastEnforced = false
        }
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
        offline = FrameLayout(this).apply { visibility = View.GONE }
        cover = ImageView(this).apply {
            setBackgroundColor(getColor(R.color.window_background))
            setImageResource(R.mipmap.ic_launcher)
            scaleType = ImageView.ScaleType.CENTER
            isClickable = true
        }
        setContentView(FrameLayout(this).apply {
            ViewCompat.setOnApplyWindowInsetsListener(this) { _, insets ->
                fun edges(types: Int) = insets.getInsets(types).run { Edges(top, right, bottom, left) }
                safeArea = SafeInsets.fromPixels(
                    edges(WindowInsetsCompat.Type.statusBars() or WindowInsetsCompat.Type.displayCutout()),
                    edges(WindowInsetsCompat.Type.navigationBars()),
                    resources.displayMetrics.density
                )
                updateSafeArea()
                insets
            }
            addView(web)
            addView(offline)
            addView(cover)
        })
        applyThemeStyle(null)
        cover.postDelayed(reveal, 1200)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (offline.visibility == View.VISIBLE) manage()
                else handlePageBack()
            }
        })
        tracker.start { sendFold() }
        connect()
    }

    private fun revealPage() {
        if (revealing) return
        revealing = true
        cover.removeCallbacks(reveal)
        cover.animate().alpha(0f).setDuration(220).withEndAction {
            cover.visibility = View.GONE
        }.start()
    }

    private fun handlePageBack() {
        val document = bridge.document
        val guard = exitGuard
        val pressedAt = SystemClock.elapsedRealtime()
        if (document.isEmpty() || !trusted()) {
            completeBack(pressedAt, false)
            return
        }
        web.evaluateJavascript("""
            (() => {
              if (window !== window.top || window.location.origin !== ${JSONObject.quote(base)}) return null;
              if (typeof window.__BenziHandleBack === "function") return window.__BenziHandleBack();
              return !window.dispatchEvent(new CustomEvent("benzi:backPressed", {cancelable: true}));
            })()
        """.trimIndent()) { result ->
            if (guard === exitGuard && document == bridge.document && trusted()) {
                completeBack(pressedAt, result?.toBooleanStrictOrNull())
            }
        }
    }

    private fun completeBack(pressedAt: Long, consumed: Boolean?) {
        exitToast?.cancel()
        exitToast = null
        when (exitGuard.press(pressedAt, consumed)) {
            BackExitGuard.Action.CONSUMED -> Unit
            BackExitGuard.Action.EXIT -> finish()
            BackExitGuard.Action.PROMPT -> {
                exitToast = Toast.makeText(this, "再按一次退出本子管理器", Toast.LENGTH_SHORT)
                exitToast?.show()
            }
        }
    }

    private fun connect() {
        offline.visibility = View.GONE
        offline.removeAllViews()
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
        resetBack()
        volumePageTurnEnabled = false
        keepAwake(false)
        immersive(false)
    }

    private fun resetBack() {
        exitGuard = BackExitGuard()
        exitToast?.cancel()
        exitToast = null
    }

    private fun renderOffline() {
        offline.removeAllViews()
        offline.addView(offlinePage(::connect, ::manage))
        offline.requestApplyInsets()
    }

    private fun fail() {
        revealPage()
        applyThemeStyle(null)
        web.removeCallbacks(timeout)
        offline.visibility = View.VISIBLE
        renderOffline()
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

        override fun onPageCommitVisible(view: WebView, url: String) {
            if (OriginGuard.allows(url, base) && trusted()) {
                inject()
                revealPage()
            }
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
            updateSafeArea()
            window.decorView.requestApplyInsets()
            web.evaluateJavascript(bridge.script(base), null)
        }
    }

    private fun updateSafeArea() {
        val area = safeArea ?: return
        if (bridge.document.isEmpty() || !trusted()) return
        web.evaluateJavascript(area.script(JSONObject.quote(base)), null)
    }

    internal fun applyThemeStyle(dark: Boolean?) {
        pageDark = dark
        val isDark = dark ?: !resources.getBoolean(R.bool.light_system_bars)
        val color = getColor(if (isDark) R.color.background_dark else R.color.background_light)
        window.setBackgroundDrawable(ColorDrawable(color))
        web.setBackgroundColor(color)
        cover.setBackgroundColor(color)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            isAppearanceLightStatusBars = !isDark
            isAppearanceLightNavigationBars = !isDark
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
        if (!::web.isInitialized) return
        if (offline.visibility == View.VISIBLE) renderOffline()
        applyThemeStyle(pageDark)
        window.decorView.requestApplyInsets()
        window.decorView.doOnPreDraw { sendFold() }
    }

    override fun onPause() {
        resetBack()
        super.onPause()
    }

    private fun configureCutout(immersive: Boolean) {
        if (Build.VERSION.SDK_INT >= 28) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = when {
                    Build.VERSION.SDK_INT >= 30 -> LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                    immersive -> LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                    else -> LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
                }
            }
        }
    }

    internal fun immersive(enabled: Boolean) {
        configureCutout(enabled)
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
            exitToast?.cancel()
            cover.removeCallbacks(reveal)
            cover.animate().cancel()
            web.removeCallbacks(timeout)
            (web.parent as? FrameLayout)?.removeView(web)
            web.destroy()
        }
        super.onDestroy()
    }
}
