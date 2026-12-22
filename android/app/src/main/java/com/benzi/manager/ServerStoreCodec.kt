package com.benzi.manager

import java.net.URI
import java.util.UUID

internal data class Server(
    val id: String,
    val name: String,
    val baseUrl: String,
    val lastUsedAt: Long,
    val wifiPrefix: String? = null
)

internal class ServerList(initial: List<Server> = emptyList()) {
    var entries = initial.sortedByDescending { it.lastUsedAt }.distinctBy { it.baseUrl }
        private set
    val active get() = entries.firstOrNull { it.lastUsedAt > 0 }

    fun connected(base: String, prefix: String?) {
        if (prefix == null) return
        entries = entries.map { if (it.baseUrl == base) it.copy(wifiPrefix = prefix) else it }
    }

    fun remove(id: String) {
        entries = entries.filterNot { it.id == id }
    }

    fun save(url: String, name: String, editId: String? = null, use: Boolean = true): Server {
        val base = requireNotNull(PairingParser.parse(url)).baseUrl
        val existing = entries.find { it.baseUrl == base }
        val previous = existing ?: entries.find { it.id == editId }
        val previousTime = active?.lastUsedAt ?: 0
        val time = if (use) maxOf(System.currentTimeMillis(), previousTime.coerceAtMost(Long.MAX_VALUE - 1) + 1)
            else previous?.lastUsedAt ?: 0
        val server = Server(previous?.id ?: UUID.randomUUID().toString(),
            name.trim().ifEmpty { base }, base, time, existing?.wifiPrefix)
        val remaining = entries.filterNot { it.id == editId || it.baseUrl == base }
        entries = (if (use) listOf(server) + remaining else remaining + server)
            .sortedByDescending { it.lastUsedAt }
        return server
    }
}

// 仅接受本应用写出的固定字段顺序，不依赖 Android 的 org.json 桩。
internal object ServerStoreCodec {
    fun deviceId(saved: String?, persist: (String) -> Unit): String {
        val value = saved.orEmpty().trim().lowercase()
        // UUID.fromString 在部分系统上也接受缩短的分段，必须再比对标准形式。
        val id = runCatching { UUID.fromString(value).toString() }.getOrNull()
            ?.takeIf { it == value } ?: UUID.randomUUID().toString()
        if (saved != id) persist(id)
        return id
    }

    private fun quote(value: String) = buildString {
        append('"')
        for (c in value) {
            if (c < ' ' || c == '"' || c == '\\') append("\\u" + c.code.toString(16).padStart(4, '0'))
            else append(c)
        }
        append('"')
    }

    fun encode(list: List<Server>) = list.joinToString(",", "[", "]") {
        val wifi = it.wifiPrefix?.let { prefix -> ""","wifiPrefix":${quote(prefix)}""" }.orEmpty()
        """{"id":${quote(it.id)},"name":${quote(it.name)},"baseUrl":${quote(it.baseUrl)},"lastUsedAt":${it.lastUsedAt}$wifi}"""
    }

    private val field = """"((?:[^"\\\x00-\x1f]++|\\u[0-9a-f]{4})*+)""""
    private val row = Regex("""\{"id":$field,"name":$field,"baseUrl":$field,"lastUsedAt":([0-9]+)(?:,"wifiPrefix":$field)?\}""")
    private val escape = Regex("""\\u([0-9a-f]{4})""")
    private fun unquote(text: String) = escape.replace(text) {
        it.groupValues[1].toInt(16).toChar().toString()
    }

    fun decode(json: String): List<Server> = runCatching {
        require(json.startsWith('[') && json.endsWith(']'))
        val result = mutableListOf<Server>()
        var pos = 1
        while (pos < json.lastIndex) {
            if (pos > 1) require(json[pos++] == ',')
            val match = requireNotNull(row.matchAt(json, pos))
            val (id, name, url, time) = match.destructured
            val uri = URI(unquote(url))
            require(uri.rawPath == "" && uri.rawQuery == null && uri.rawFragment == null)
            val base = requireNotNull(OriginGuard.origin(uri))
            result.add(Server(unquote(id), unquote(name), base, time.toLong(), match.groups[5]?.value))
            pos = match.range.last + 1
        }
        result
    }.getOrDefault(emptyList())
}
