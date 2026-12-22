package com.benzi.manager

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.webkit.JavascriptInterface
import android.widget.Toast
import org.json.JSONObject

internal class BenziBridge(
    private val host: WebViewActivity,
    private val deviceId: String,
    @Volatile var fold: FoldState
) {
    // addJavascriptInterface 对子框架也可见。只把本次导航的凭据交给主文档闭包。
    @Volatile var document = ""
    private fun request(key: String?, action: WebViewActivity.() -> Unit) {
        host.runOnUiThread {
            if (document.isNotEmpty() && key == document && host.trusted()) host.action()
        }
    }

    @JavascriptInterface fun getFoldState() = fold.json()

    // 同步调用不能等待主线程，仅可信主文档闭包持有当前导航的随机凭据。
    @JavascriptInterface fun deviceId(key: String?): String =
        if (!key.isNullOrEmpty() && key == document) deviceId else ""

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

    @JavascriptInterface fun openReleaseUrl(key: String?, url: String?) = request(key) {
        if (url == null || !ReleaseUrl.allows(url)) return@request
        try {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE))
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, "没有可打开发布页的应用", Toast.LENGTH_SHORT).show()
        } catch (_: SecurityException) {
            Toast.makeText(this, "系统不允许打开发布页", Toast.LENGTH_SHORT).show()
        }
    }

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
            app: { deviceId: () => b.deviceId(key), openReleaseUrl: url => b.openReleaseUrl(key, url) },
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
          // 主题初始化可能早于桥接注入，补同步首帧已经选定的主题。
          const scheme = document.documentElement?.style.colorScheme;
          if (scheme === "dark" || scheme === "light") b.setThemeStyle(key, scheme === "dark");
          window.dispatchEvent(new CustomEvent("benzi:nativeReady"));
          window.dispatchEvent(new CustomEvent("benzi:foldState", {detail: JSON.parse(b.getFoldState())}));
        })()
    """.trimIndent()
}
