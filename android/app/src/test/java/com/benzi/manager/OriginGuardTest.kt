package com.benzi.manager

import org.junit.Assert.*
import org.junit.Test

class OriginGuardTest {
    private val base = "https://example.org"

    @Test fun sameOrigin() {
        assertTrue(OriginGuard.allows("HTTPS://EXAMPLE.ORG:443/mobile/?pair=a", base))
        assertTrue(OriginGuard.allows("http://nas:9000/path", "http://nas:9000"))
    }

    @Test fun ipv6Origins() {
        assertTrue(OriginGuard.allows("http://[2001:db8::1]/mobile/", "http://[2001:0db8:0:0:0:0:0:1]"))
        assertTrue(OriginGuard.allows("https://[::ffff:c000:201]", "https://[::ffff:192.0.2.1]"))
        assertFalse(OriginGuard.allows("https://192.0.2.1", "https://[::ffff:192.0.2.1]"))
        assertFalse(OriginGuard.allows("http://[2001:db8::2]", "http://[2001:db8::1]"))
    }

    @Test fun reject() {
        for (url in listOf(null, "broken", "file:///demo", "javascript:alert(1)",
            "http://example.org", "https://example.org:444", "https://example.org.evil",
            "https://example.org@evil", "https://evil@example.org", "https://example.org\\@evil")) {
            assertFalse(url, OriginGuard.allows(url, base))
        }
        assertFalse(OriginGuard.allows("broken", "broken"))
    }
}
