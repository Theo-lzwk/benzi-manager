package com.benzi.manager

import android.content.Context
import android.content.res.ColorStateList
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.widget.ProgressBar
import java.net.Inet4Address

@Suppress("DEPRECATION")
internal fun Context.networkState(): NetworkState {
    val manager = getSystemService(ConnectivityManager::class.java)
        ?: return NetworkState(false, false, null)
    val active = manager.activeNetwork
    fun isWifi(network: Network): Boolean {
        val capabilities = manager.getNetworkCapabilities(network) ?: return false
        return capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) &&
            !capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
    }
    // 默认网络可能是移动数据或 VPN，网段应取实际连接的 Wi-Fi 接口。
    val wifi = active?.takeIf(::isWifi) ?: manager.allNetworks.firstOrNull(::isWifi)
    val address = wifi?.let { manager.getLinkProperties(it) }?.linkAddresses
        ?.firstOrNull { it.address is Inet4Address }?.address?.hostAddress
    return NetworkState(active != null || wifi != null, wifi != null, address?.let(::ipv4Prefix))
}

internal enum class Stage(val title: String, val step: Int) {
    CHECK("检查网络环境…", 1), CONNECT("连接服务器…", 2), LOAD("加载书架页面…", 3)
}

internal fun Context.progressPage(stage: Stage, base: String, cancel: () -> Unit) = serverPage(true) {
    append(card(stage.title) {
        append(label("${stage.step} / 3    $base", 14f, R.color.secondary_text), 8)
        append(ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply {
            isIndeterminate = true
            indeterminateTintList = ColorStateList.valueOf(getColor(R.color.app_accent))
        }, 16)
        append(action("取消", click = cancel), 20)
    })
}

internal fun Context.noticePage(
    notice: WifiNotice, settings: () -> Unit, proceed: () -> Unit, manage: () -> Unit
) = serverPage(true) {
    val missing = notice == WifiNotice.DISCONNECTED
    append(card(if (missing) "当前未连接 Wi-Fi" else "当前处于不同的 Wi-Fi 环境") {
        append(label(if (missing) "局域网服务器可能无法访问。建议开启 Wi-Fi，或改用外部访问地址。"
            else "当前网段与上次连接或服务器所在的网段不同，可能无法连接此局域网服务器。",
            15f, R.color.secondary_text), 12)
        if (missing) append(action("前往 Wi-Fi 设置", true, settings), 22)
        append(action(if (missing) "仍然尝试" else "仍然继续", !missing, proceed), if (missing) 10 else 22)
        append(action("切换服务器", click = manage), 10)
    })
}

internal fun Context.offlinePage(reason: String, retry: () -> Unit, manage: () -> Unit, scan: () -> Unit) =
    serverPage(true) {
        append(card("无法连接服务器") {
            append(label(reason, 15f, R.color.error_text), 12)
            append(action("重试", true, retry), 22)
            append(action("切换服务器", click = manage), 10)
            append(action("扫码配对", click = scan), 10)
        })
    }
