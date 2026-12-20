package com.benzi.manager

import android.os.Build
import android.webkit.JavascriptInterface
import org.json.JSONObject

internal class BenziBridge(
    private val host: WebViewActivity,
    private val deviceId: String,
    @Volatile var fold: FoldState
) {
    // addJavascriptInterface 对子框架也可见。只把本次导航的凭据交给主文档闭包。
    var document = ""
    private fun request(key: String?, action: WebViewActivity.() -> Unit) {
        host.runOnUiThread {
            if (document.isNotEmpty() && key == document && host.trusted()) host.action()
        }
    }

    @JavascriptInterface fun getFoldState() = fold.json()
    // 安装标识只随可信主文档脚本下发，不在子框架可见的底层接口暴露。
    private fun getAppInfo() = JSONObject()
        .put("appVersion", BuildConfig.VERSION_NAME)
        .put("versionCode", BuildConfig.VERSION_CODE)
        .put("sdkInt", Build.VERSION.SDK_INT)
        .put("deviceId", deviceId)
        .put("deviceModel", Build.MODEL.orEmpty().replace(Regex("[\\s\\p{Cc}]+"), " ")
            .trim().takeUnless { it.isEmpty() || it.equals("unknown", true) } ?: "Android")
        .toString()

    @JavascriptInterface fun setThemeStyle(key: String?, isDark: Boolean) =
        request(key) { applyThemeStyle(isDark) }

    @JavascriptInterface fun setImmersive(key: String?, enabled: Boolean) =
        request(key) { immersive(enabled) }

    @JavascriptInterface fun setKeepScreenOn(key: String?, enabled: Boolean) =
        request(key) { keepAwake(enabled) }

    @JavascriptInterface fun setVolumePageTurn(key: String?, enabled: Boolean) =
        request(key) { volumePageTurnEnabled = enabled }

    @JavascriptInterface fun openServerManager(key: String?) = request(key) { manage() }
    @JavascriptInterface fun scanQr(key: String?) = request(key) { scan() }
    @JavascriptInterface fun savePairing(key: String?, baseUrl: String?, name: String?) =
        request(key) { saveCurrent(baseUrl.orEmpty(), name.orEmpty()) }

    fun script(origin: String) = """
        (() => {
          if (window !== window.top || window.location.origin !== ${JSONObject.quote(origin)}) return;
          const b = window.__BenziAndroidBridge, key = "$document";
          if (!b) return;
          window.BenziNative = Object.freeze({
            apiVersion: 1, platform: "android",
            device: {
              getFoldState: () => JSON.parse(b.getFoldState()),
              getAppInfo: () => (${getAppInfo()})
            },
            display: {
              setThemeStyle: isDark => b.setThemeStyle(key, !!isDark),
              setImmersive: on => b.setImmersive(key, !!on),
              setKeepScreenOn: on => b.setKeepScreenOn(key, !!on)
            },
            input: { setVolumePageTurn: on => b.setVolumePageTurn(key, !!on) },
            server: {
              openServerManager: () => b.openServerManager(key),
              scanQr: () => b.scanQr(key),
              savePairing: (url, name) => b.savePairing(key, url, name)
            },
            media: {
              capabilities: () => ({version: 0, backgroundAudio: false, mediaSession: false}),
              setMetadata: metaJson => {},
              setPlaybackState: stateJson => {}
            }
          });
          window.dispatchEvent(new CustomEvent("benzi:foldState", {detail: JSON.parse(b.getFoldState())}));
        })()
    """.trimIndent()
}
