package com.benzi.manager

import java.util.UUID

// Intent 和系统保存的任务只带服务器来源和随机索引。进程丢失后不再重放配对。
internal object WebLaunch {
    private var pending: Pair<String, Pairing>? = null

    fun prepare(pair: Pairing): String? {
        pending = pair.takeIf { it.pairToken != null }?.let { UUID.randomUUID().toString() to it }
        return pending?.first
    }

    fun resolve(base: String, ticket: String?, saved: Set<String>): Pairing? {
        val origin = PairingParser.parse(base)?.takeIf { it.baseUrl == base && base in saved } ?: return null
        val next = pending ?: return origin
        if (ticket != next.first || next.second.baseUrl != base) return origin
        pending = null
        return next.second
    }

    fun keep(current: String, next: Pairing) = current == next.baseUrl && next.pairToken == null
}
