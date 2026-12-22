package com.benzi.manager

import org.junit.Assert.*
import org.junit.Test

class ConnectionPolicyTest {
    @Test fun privateRangesAndLocalNames() {
        for (host in listOf("10.0.0.0", "172.16.0.1", "172.31.255.255", "192.168.1.3", "NAS.Local.")) {
            assertTrue(isLan(host))
        }
        for (host in listOf("172.15.1.2", "172.32.1.2", "192.169.0.1", "192.168.4.256",
            "10.2.3", "10.-1.2.3", "nas.local.example", "100.64.0.1", "example.org")) {
            assertFalse(isLan(host))
        }
    }

    @Test fun noWifiOnlyWarnsForLan() {
        val mobile = NetworkState(true, false, null)
        assertEquals(WifiNotice.DISCONNECTED, wifiNotice("nas.local", mobile, null))
        assertEquals(WifiNotice.DISCONNECTED, wifiNotice("10.0.0.9", mobile.copy(online = false), null))
        assertNull(wifiNotice("example.org", mobile, "10.0.0"))
    }

    @Test fun compareBothPreviousAndTargetWithoutGuessingMissingPrefixes() {
        val wifi = NetworkState(true, true, ipv4Prefix("192.168.1.41"))
        assertEquals("192.168.1", wifi.prefix)
        assertNull(ipv4Prefix("::1"))
        assertNull(wifiNotice("192.168.1.2", wifi, wifi.prefix))
        assertNull(wifiNotice("nas.local", wifi, null))
        assertNull(wifiNotice("10.0.0.2", wifi.copy(prefix = null), "10.0.0"))
        assertEquals(WifiNotice.DIFFERENT, wifiNotice("nas.local", wifi, "192.168.10"))
        assertEquals(WifiNotice.DIFFERENT, wifiNotice("192.168.1.2", wifi, "192.168.2"))
        assertEquals(WifiNotice.DIFFERENT, wifiNotice("10.0.0.2", wifi, wifi.prefix))
    }

    @Test fun preservePrefixOnlyForSameOriginAndKnownSuccess() {
        val old = """[{"id":"a","name":"A","baseUrl":"http://nas.local","lastUsedAt":1}]"""
        val list = ServerList(ServerStoreCodec.decode(old))
        assertNull(list.entries.single().wifiPrefix)
        list.connected("http://nas.local", "10.0.1")
        list.connected("http://nas.local", null)
        list.save("http://nas.local", "改名")
        list.save("https://other", "其他")
        val restored = ServerStoreCodec.decode(ServerStoreCodec.encode(list.entries))
        assertNull(restored.first().wifiPrefix)
        assertEquals("10.0.1", restored.last().wifiPrefix)
        assertNull(list.save("http://new.local", "新", "a", use = false).wifiPrefix)
    }

    @Test fun failuresDistinguishNetworkAddressTlsAndHttp() {
        assertEquals(NO_NETWORK, connectionError(-2, false))
        assertEquals(TIMEOUT, connectionError(-8, true))
        assertEquals(TLS_ERROR, connectionError(-11, true))
        assertTrue(connectionError(-6, true).contains("拒绝"))
        assertTrue(connectionError(-2, true).contains("解析"))
        assertTrue(connectionError(-12, true).contains("格式"))
        assertTrue(connectionError(-1, true).contains("中断"))
        assertTrue(httpError(403).contains("HTTP 403"))
        assertTrue(httpError(503).contains("HTTP 503"))
    }

    @Test fun stableIdUsesFirstSixteenDigestBytesOrUuidFallback() {
        repeat(2) {
            assertEquals("ba7816bf8f01cfea414140de5dae2223", stableDeviceId("abc") { error("不应回退") })
        }
        assertNotEquals(stableDeviceId("abc") { "" }, stableDeviceId("def") { "" })
        for (missing in listOf(null, "", " ")) {
            assertEquals("saved", stableDeviceId(missing) { "saved" })
        }
    }
}
