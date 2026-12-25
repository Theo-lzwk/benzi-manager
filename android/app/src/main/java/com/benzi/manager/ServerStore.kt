package com.benzi.manager

import android.content.Context
import android.provider.Settings

internal class ServerStore(context: Context) {
    private val prefs = context.getSharedPreferences("servers", Context.MODE_PRIVATE)
    val deviceId by lazy {
        val secureId = runCatching {
            Settings.Secure.getString(context.contentResolver, Settings.Secure.ANDROID_ID)
        }.getOrNull()
        stableDeviceId(secureId) {
            ServerStoreCodec.deviceId(prefs.getString("deviceId", null)) {
                prefs.edit().putString("deviceId", it).apply()
            }
        }
    }

    fun read() = ServerList(ServerStoreCodec.decode(prefs.getString("list", null) ?: "[]"))

    fun <T> update(change: ServerList.() -> T): T {
        val list = read()
        val result = list.change()
        prefs.edit().putString("list", ServerStoreCodec.encode(list.entries)).apply()
        return result
    }
}
