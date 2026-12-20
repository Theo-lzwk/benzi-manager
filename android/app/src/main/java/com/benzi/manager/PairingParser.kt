package com.benzi.manager

import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder

internal data class Pairing(val baseUrl: String, val pairToken: String?, val serverName: String?) {
    fun mobileUrl(): String = "$baseUrl/mobile/" +
        (pairToken?.let { "?pair=" + URLEncoder.encode(it, "UTF-8") } ?: "")
}

internal object OriginGuard {
    fun origin(uri: URI): String? {
        val scheme = uri.scheme?.lowercase()
        if (scheme != "http" && scheme != "https") return null
        val host = uri.host?.lowercase() ?: return null
        if (uri.rawUserInfo != null || uri.rawAuthority.endsWith(':') || '%' in host) return null
        val port = uri.port
        if (port != -1 && port !in 1..65535) return null
        val default = if (scheme == "https") 443 else 80
        val canonicalHost = if (host.startsWith("[")) canonicalIpv6(host) else host
        return "$scheme://$canonicalHost" + if (port == -1 || port == default) "" else ":$port"
    }

    // URI ??? IPv6 ?????????????? WebView ? origin ??????
    private fun canonicalIpv6(host: String): String {
        fun words(part: String): List<Int> = part.split(':').filter { it.isNotEmpty() }.flatMap { word ->
            if ('.' in word) {
                val octets = word.split('.').map(String::toInt)
                listOf(octets[0] * 256 + octets[1], octets[2] * 256 + octets[3])
            } else listOf(word.toInt(16))
        }
        val halves = host.removeSurrounding("[", "]").split("::", limit = 2)
        val left = words(halves[0])
        val right = halves.getOrNull(1)?.let(::words).orEmpty()
        val groups = left + List(8 - left.size - right.size) { 0 } + right
        var bestStart = 0
        var bestLength = 1
        var runLength = 0
        for (i in groups.indices) {
            runLength = if (groups[i] == 0) runLength + 1 else 0
            if (runLength > bestLength) {
                bestStart = i - runLength + 1
                bestLength = runLength
            }
        }
        val hex = groups.map { it.toString(16) }
        if (bestLength == 1) return "[${hex.joinToString(":")}]"
        return "[${hex.take(bestStart).joinToString(":")}::${hex.drop(bestStart + bestLength).joinToString(":")}]"
    }

    fun allows(url: String?, baseUrl: String): Boolean = runCatching {
        val target = origin(URI(baseUrl)) ?: return false
        url != null && origin(URI(url)) == target
    }.getOrDefault(false)
}

internal object PairingParser {
    fun parse(raw: String): Pairing? = runCatching {
        val uri = URI(raw.trim())
        val base = OriginGuard.origin(uri) ?: return null
        if (uri.fragment != null || uri.rawPath !in listOf("", "/", "/mobile", "/mobile/")) return null
        val query = uri.rawQuery ?: return Pairing(base, null, null)
        if (!uri.rawPath.startsWith("/mobile")) return null
        val params = mutableMapOf<String, String>()
        for (item in query.split('&')) {
            val key = item.substringBefore('=')
            if (key !in listOf("pair", "name") || key in params || '=' !in item) return null
            params[key] = URLDecoder.decode(item.substringAfter('='), "UTF-8")
        }
        val token = params["pair"]?.takeIf { it.isNotBlank() } ?: return null
        Pairing(base, token, params["name"])
    }.getOrNull()
}
