package com.benzi.manager

import org.junit.Assert.*
import org.junit.Test

class PairingParserTest {
    @Test fun pairing() {
        val pair = requireNotNull(PairingParser.parse(
            "http://192.168.1.10:18420/mobile/?pair=a%2Bb%3D&name=%E4%B9%A6%E6%88%BF+%26+%2B"))
        assertEquals("http://192.168.1.10:18420", pair.baseUrl)
        assertEquals("a+b=", pair.pairToken)
        assertEquals("书房 & +", pair.serverName)
        assertEquals("http://192.168.1.10:18420/mobile/?pair=a%2Bb%3D", pair.mobileUrl())
    }

    @Test fun plain() {
        assertEquals(Pairing("https://example.org", null, null),
            PairingParser.parse(" HTTPS://Example.ORG:443/ "))
        assertEquals("http://nas", PairingParser.parse("http://NAS:80")?.baseUrl)
    }

    @Test fun ipv6Normalization() {
        assertEquals("http://[2001:db8::1]",
            PairingParser.parse("http://[2001:0db8:0:0:0:0:0:1]:80/")?.baseUrl)
        assertEquals("https://[::ffff:c000:201]",
            PairingParser.parse("https://[::ffff:192.0.2.1]")?.baseUrl)
        assertEquals("https://[1::2:0:0:3:4]",
            PairingParser.parse("https://[1:0:0:2:0:0:3:4]")?.baseUrl)
    }

    @Test fun malformed() {
        for (url in listOf("javascript:alert(1)", "file:///demo", "content://x", "https://",
            "http://x:65536", "http://user@x", "http://x/mobile/?pair=",
            "http://x/mobile/?pair=a&pair=b", "http://x/mobile/?pair=%zz")) {
            assertNull(url, PairingParser.parse(url))
        }
    }
}
