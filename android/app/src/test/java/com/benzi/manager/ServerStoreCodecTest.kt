package com.benzi.manager

import org.junit.Assert.*
import org.junit.Test

class ServerStoreCodecTest {
    @Test fun deviceIdPersistsAcrossReads() {
        var stored: String? = null
        val first = ServerStoreCodec.deviceId(stored) { stored = it }
        assertEquals(first, stored)
        assertEquals(4, java.util.UUID.fromString(first).version())
        assertEquals(first, ServerStoreCodec.deviceId(stored) { fail("重复写入") })
    }

    @Test fun normalizeOrReplaceDeviceId() {
        val id = "e08f91ad-2cce-41e5-a113-b008faa01dbc"
        var stored = ""
        assertEquals(id, ServerStoreCodec.deviceId("  ${id.uppercase()} ") { stored = it })
        assertEquals(id, stored)
        for (bad in listOf("", "bad", "1-1-1-1-1")) {
            val replacement = ServerStoreCodec.deviceId(bad) { stored = it }
            assertEquals(replacement, stored)
            assertEquals(4, java.util.UUID.fromString(replacement).version())
        }
    }

    @Test fun roundTrip() {
        val list = ServerList()
        list.save("http://nas:80/", "书房 \"A\"\n\\u0022")
        list.save("https://other", "二")
        val encoded = ServerStoreCodec.encode(list.entries)
        assertEquals(list.entries, ServerStoreCodec.decode(encoded))
        assertEquals(emptyList<Server>(), ServerStoreCodec.decode("[]"))
    }

    @Test fun recentAndDelete() {
        val list = ServerList()
        val one = list.save("https://ONE/", "一")
        val two = list.save("http://two", "二")
        assertEquals(two, list.active)
        val recent = list.save("https://one:443", "改名")
        assertEquals(2, list.entries.size)
        assertEquals(one.id, recent.id)
        assertTrue(recent.lastUsedAt > two.lastUsedAt)
        assertEquals(recent, list.active)
        list.remove(recent.id)
        assertEquals(two, list.active)
        list.remove(two.id)
        assertNull(list.active)
    }

    @Test fun editWithoutConnecting() {
        val list = ServerList()
        val server = list.save("http://old", "旧", use = false)
        list.save("https://new", "新", server.id, use = false)
        assertEquals("https://new", list.entries.single().baseUrl)
        assertNull(list.active)
    }

    @Test fun existingIpv6EntriesNormalizeWithoutLosingOtherServers() {
        val old = listOf(Server("newer", "new", "http://[2001:db8::1]", 2),
            Server("older", "old", "http://[2001:0db8:0:0:0:0:0:1]", 1),
            Server("other", "other", "http://nas", 3))
        val list = ServerList(ServerStoreCodec.decode(ServerStoreCodec.encode(old)))
        assertEquals(listOf("other", "newer"), list.entries.map { it.id })
        assertEquals("http://[2001:db8::1]", list.entries[1].baseUrl)
    }

    @Test fun maxTimestampStillKeepsLatestFirst() {
        val list = ServerList(listOf(Server("id", "old", "http://old", Long.MAX_VALUE)))
        val latest = list.save("https://new", "new")
        assertEquals(latest, list.active)
        assertEquals(Long.MAX_VALUE, latest.lastUsedAt)
        assertEquals(latest, ServerList(ServerStoreCodec.decode(
            ServerStoreCodec.encode(list.entries))).active)
    }

    @Test fun corrupted() {
        val valid = ServerStoreCodec.encode(listOf(Server("id", "a", "http://a", 4)))
        for (bad in listOf("", "[{}]", valid.dropLast(1), valid.replace("http:", "file:"), "[,]")) {
            assertTrue(ServerStoreCodec.decode(bad).isEmpty())
        }
    }
}
