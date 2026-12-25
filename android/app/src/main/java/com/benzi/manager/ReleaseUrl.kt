package com.benzi.manager

import java.net.URI

internal object ReleaseUrl {
    private const val PREFIX = "https://github.com/Theo-lzwk/benzi-manager/releases/"

    fun allows(url: String): Boolean {
        if (!url.startsWith(PREFIX) || !OriginGuard.allows(url, PREFIX)) return false
        // 同源仍可能通过编码的点段或分隔符跳出 releases 目录。
        val path = URI(url).path
        return path.none { it == '\\' || it == '%' || it.isISOControl() } &&
            path.split('/').none { it == "." || it == ".." }
    }
}
