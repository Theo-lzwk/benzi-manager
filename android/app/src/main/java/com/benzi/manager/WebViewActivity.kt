package com.benzi.manager

import android.app.ActivityOptions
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
import java.net.URI
import android.provider.Settings
import android.net.http.SslError
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class WebViewActivity : AppCompatActivity() {
    private val store by lazy { ServerStore(this) }
    private val tracker by lazy { FoldTracker(this, web) }
    private val bridge by lazy { BenziBridge(this, store.deviceId, tracker.current()) }
    private lateinit var web: WebView
    private lateinit var connectionLayer: FrameLayout
    private lateinit var base: String
    private lateinit var entry: String
    private var stage: Stage? = Stage.CHECK
    private var notice: WifiNotice? = null
    private var failure: String? = null
    private var check: Job? = null
    private var mainUrl: String? = null
    private val settings = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (notice != null && !isFinishing) connect()
    }
    private var safeArea: SafeInsets? = null
    private var pageDark: Boolean? = null
    private var exitGuard = BackExitGuard()
    private var exitToast: Toast? = null
    internal var volumePageTurnEnabled = false
    private var scanDocument: String? = null
    private val timeout = Runnable { fail(TIMEOUT) }
    private val scanner = registerForActivityResult(ScanContract()) { result ->
        val current = scanDocument != null && scanDocument == bridge.document
        scanDocument = null
        if (current && trusted()) result.contents?.let {
            val pair = PairingParser.parse(it)
            if (pair != null && pair.pairToken != null && pair.baseUrl != base) {
                store.update { save(pair.baseUrl, pair.serverName ?: pair.baseUrl) }
                launch(pair)
            } else {
                event("qrResult", JSONObject().put("raw", it).toString())
            }
        }
    }

    internal fun trusted() = !isFinishing && !isDestroyed && failure == null && notice == null &&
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
        leave(false)
    }

    private fun leave(scan: Boolean) {
        if (isFinishing) return
        val manager = Intent(this, ServerListActivity::class.java).putExtra("manage", true).putExtra("scan", scan)
        // 保留已就绪的 WebView，服务器列表中选回同源时直接恢复该文档。
        if (::web.isInitialized && stage == null && trusted()) {
            val options = ActivityOptions.makeCustomAnimation(this, android.R.anim.fade_in, android.R.anim.fade_out)
            startActivity(manager, options.toBundle())
            return
        }
        check?.cancel()
        if (::web.isInitialized) {
            web.removeCallbacks(timeout)
            bridge.document = ""
            web.stopLoading()
        }
        fadeTo(manager)
    }

    private fun resolve(source: Intent) = WebLaunch.resolve(
        source.getStringExtra("base").orEmpty(), source.getStringExtra("ticket"),
        store.read().entries.map { it.baseUrl }.toSet()
    )

    private fun launch(pair: Pairing) {
        fadeTo(Intent(this, WebViewActivity::class.java)
            .putExtra("base", pair.baseUrl).putExtra("ticket", WebLaunch.prepare(pair)))
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        val next = resolve(intent) ?: return
        if (::web.isInitialized && failure == null && WebLaunch.keep(base, next)) {
            setIntent(intent)
            resetBack()
            return
        }
        // 切源或显式配对时隔离旧文档和异步回调。
        launch(next)
    }

    @Suppress("SetJavaScriptEnabled", "DEPRECATION")
    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val target = resolve(intent) ?: return manage()
        base = target.baseUrl
        entry = target.mobileUrl()
        WindowCompat.setDecorFitsSystemWindows(window, false)
        configureCutout()
        web = WebView(this).apply { isSaveEnabled = false }
        // 页面未绘制时透出窗口底色，切换主题无需重置 WebView 背景。
        web.setBackgroundColor(android.graphics.Color.TRANSPARENT)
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
        web.webChromeClient = object : WebChromeClient() {
            override fun onProgressChanged(view: WebView, newProgress: Int) {
                // 收到主文档后加载子资源，部分系统的可见提交回调晚于完成回调。
                if (stage == Stage.CONNECT && newProgress >= 20 && bridge.document.isNotEmpty() && trusted()) {
                    stage = Stage.LOAD
                    renderOverlay()
                }
            }
        }
        connectionLayer = FrameLayout(this).apply { isClickable = true }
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
            addView(connectionLayer)
        })
        applyThemeStyle(null)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (connectionLayer.visibility == View.VISIBLE) manage()
                else handlePageBack()
            }
        })
        tracker.start { sendFold() }
        connect()
    }

    private fun revealPage() {
        if (stage == null) return
        stage = null
        connectionLayer.animate().alpha(0f).setDuration(220).withEndAction {
            connectionLayer.visibility = View.GONE
            connectionLayer.removeAllViews()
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
        check?.cancel()
        notice = null
        stage = Stage.CHECK
        renderOverlay()
        check = lifecycleScope.launch {
            val network = withContext(Dispatchers.IO) { networkState() }
            if (isFinishing) return@launch
            val previous = store.read().entries.find { it.baseUrl == base }?.wifiPrefix
            notice = wifiNotice(URI(base).host, network, previous)
            when {
                notice != null -> renderOverlay()
                !network.online -> fail(NO_NETWORK)
                else -> load()
            }
        }
    }

    private fun load() {
        notice = null
        stage = Stage.CONNECT
        renderOverlay()
        armTimeout()
        web.loadUrl(entry)
    }

    private fun wifiSettings() {
        runCatching { settings.launch(Intent(Settings.ACTION_WIFI_SETTINGS)) }.onFailure {
            Toast.makeText(this, "请在系统设置中开启 Wi-Fi", Toast.LENGTH_LONG).show()
        }
    }

    private fun renderOverlay() {
        val error = failure
        val warning = notice
        val page = when {
            error != null -> offlinePage(error, {
                // 新实例隔离前一次导航迟到的 WebView 回调。
                launch(PairingParser.parse(entry) ?: Pairing(base, null, null))
            }, ::manage) { leave(true) }
            warning != null -> noticePage(warning, ::wifiSettings, ::load, ::manage)
            else -> progressPage(stage ?: return, base, ::manage)
        }
        connectionLayer.animate().cancel()
        connectionLayer.alpha = 1f
        connectionLayer.visibility = View.VISIBLE
        connectionLayer.removeAllViews()
        connectionLayer.addView(page)
        connectionLayer.requestApplyInsets()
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

    private fun fail(reason: String) {
        if (isFinishing || isDestroyed || failure != null) return
        failure = reason
        bridge.document = ""
        check?.cancel()
        stage = null
        applyThemeStyle(null)
        web.removeCallbacks(timeout)
        renderOverlay()
        web.visibility = View.GONE
        resetReader()
        web.stopLoading()
    }

    private inner class Client : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val blocked = !OriginGuard.allows(request.url.toString(), base)
            if (blocked && request.isForMainFrame && stage != null) {
                fail("服务器跳转到了不受信任的地址。")
            }
            return blocked
        }

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
            if (OriginGuard.allows(request.url.toString(), base)) return null
            return WebResourceResponse("text/plain", "utf-8", 403, "Forbidden", emptyMap(), null)
        }

        override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
            if (failure != null || isFinishing || isDestroyed) return
            if (!OriginGuard.allows(url, base)) return fail("服务器跳转到了不受信任的地址。")
            resetReader()
            if (stage == null) armTimeout()
            mainUrl = url
            bridge.document = UUID.randomUUID().toString()
            inject()
        }

        override fun onPageCommitVisible(view: WebView, url: String) {
            if (OriginGuard.allows(url, base) && trusted()) {
                inject()
                if (stage == Stage.CONNECT) {
                    stage = Stage.LOAD
                    renderOverlay()
                }
            }
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (!OriginGuard.allows(url, base) || !trusted()) return
            // 配对页面会通过 history.replaceState 清除查询参数。
            if (url != mainUrl && url != view.url) return
            val document = bridge.document
            if (document.isEmpty()) return
            inject()
            if (stage == null) {
                completeLoad()
                return
            }
            // 页面完成回调不保证当前文档已可绘制，保留进度与取消直到可见状态就绪。
            view.postVisualStateCallback(SystemClock.elapsedRealtime(), object : WebView.VisualStateCallback() {
                override fun onComplete(requestId: Long) {
                    if (stage != null && bridge.document == document && trusted()) completeLoad()
                }
            })
        }

        private fun completeLoad() {
            web.removeCallbacks(timeout)
            val prefix = networkState().prefix
            if (prefix != null) store.update { connected(base, prefix) }
            revealPage()
            entry = "$base/mobile/"
            CookieManager.getInstance().flush()
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (request.isForMainFrame) fail(connectionError(error.errorCode, networkState().online))
        }

        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            handler.cancel()
            if (error.url == mainUrl || error.url == view.url || error.url == entry) fail(TLS_ERROR)
        }

        override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
            if (request.isForMainFrame) fail(httpError(response.statusCode))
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
        // 页面自行绘制主题，避免在切换时重置 WebView 和启动遮罩的背景。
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
        if (connectionLayer.visibility == View.VISIBLE) renderOverlay()
        applyThemeStyle(pageDark)
        window.decorView.requestApplyInsets()
        window.decorView.doOnPreDraw { sendFold() }
    }

    override fun onResume() {
        super.onResume()
        if (::web.isInitialized) {
            if (store.read().entries.none { it.baseUrl == base }) {
                manage()
                return
            }
            web.onResume()
        }
    }

    override fun onPause() {
        if (::web.isInitialized) {
            web.onPause()
            CookieManager.getInstance().flush()
        }
        resetBack()
        super.onPause()
    }

    private fun configureCutout() {
        if (Build.VERSION.SDK_INT >= 28) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= 30)
                    LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                else LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
    }

    internal fun immersive(enabled: Boolean) {
        configureCutout()
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_DEFAULT
        if (enabled) {
            // 阅读区域仍延伸至透明导航栏下方，保留 Android 系统侧滑返回。
            controller.show(WindowInsetsCompat.Type.navigationBars())
            controller.hide(WindowInsetsCompat.Type.statusBars())
        } else controller.show(WindowInsetsCompat.Type.systemBars())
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
            check?.cancel()
            bridge.document = ""
            connectionLayer.animate().cancel()
            web.removeCallbacks(timeout)
            (web.parent as? FrameLayout)?.removeView(web)
            web.destroy()
        }
        super.onDestroy()
    }
}
