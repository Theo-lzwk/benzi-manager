package com.benzi.manager

import java.security.MessageDigest

internal fun stableDeviceId(androidId: String?, fallback: () -> String): String {
    if (androidId.isNullOrBlank()) return fallback()
    val digest = MessageDigest.getInstance("SHA-256").digest(androidId.toByteArray())
    return digest.take(16).joinToString("") { (it.toInt() and 255).toString(16).padStart(2, '0') }
}

internal enum class WifiNotice { DISCONNECTED, DIFFERENT }

internal data class NetworkState(val online: Boolean, val wifi: Boolean, val prefix: String?)

private fun ipv4(host: String): List<Int>? {
    val parts = host.split('.')
    if (parts.size != 4) return null
    return parts.map { part ->
        if (part.length !in 1..3 || part.any { it !in '0'..'9' }) return null
        part.toInt().takeIf { it <= 255 } ?: return null
    }
}

internal fun ipv4Prefix(address: String) = ipv4(address)?.take(3)?.joinToString(".")

internal fun isLan(host: String): Boolean {
    if (host.trimEnd('.').endsWith(".local", ignoreCase = true)) return true
    val (a, b) = ipv4(host) ?: return false
    return a == 10 || a == 192 && b == 168 || a == 172 && b in 16..31
}

internal fun wifiNotice(host: String, network: NetworkState, previous: String?): WifiNotice? {
    if (!isLan(host)) return null
    if (!network.wifi) return WifiNotice.DISCONNECTED
    val current = network.prefix ?: return null
    val target = ipv4Prefix(host)
    return if ((previous != null && previous != current) || (target != null && target != current))
        WifiNotice.DIFFERENT else null
}

internal const val TIMEOUT = "连接超时，请检查网络和服务器地址。"
internal const val TLS_ERROR = "TLS 握手失败或证书无效，请检查服务器证书。"
internal const val NO_NETWORK = "网络不可用，请检查设备的网络连接。"

// 对应 WebViewClient.ERROR_*，保持纯 JVM 可测。
internal fun connectionError(code: Int, online: Boolean): String = when {
    code == -11 -> TLS_ERROR
    code == -12 || code == -10 -> "地址格式无效，请输入完整的 http:// 或 https:// 地址。"
    !online -> NO_NETWORK
    code == -8 -> TIMEOUT
    code == -6 -> "服务器未开启或拒绝连接，请确认电脑端已开启跨端访问并检查端口。"
    code == -2 -> "无法解析服务器名称，请检查地址和网络。"
    else -> "连接中断，请检查网络和电脑端的跨端访问设置。"
}

internal fun httpError(status: Int) = when (status) {
    in 500..599 -> "服务器处理请求失败（HTTP $status），请检查电脑端服务。"
    in 400..499 -> "服务器无法接受请求（HTTP $status），请检查地址或访问权限。"
    else -> "服务器响应异常（HTTP $status）。"
}
