package com.benzi.manager

import org.junit.Test

class WebLaunchTest {
    private val a = "https://a.example"
    private val b = "https://b.example"
    private val saved = setOf(a, b)

    @Test fun pairingIsBoundToOriginAndConsumedOnce() {
        val pair = Pairing(a, "synthetic", "测试")
        val ticket = WebLaunch.prepare(pair)
        check(ticket != null)
        check(WebLaunch.resolve(b, ticket, saved)?.pairToken == null)
        check(pair == WebLaunch.resolve(a, ticket, saved))
        check(a + "/mobile/" == WebLaunch.resolve(a, ticket, saved)?.mobileUrl())
    }

    @Test fun staleIntentCannotReplayOrBypassOrigin() {
        val ticket = WebLaunch.prepare(Pairing(a, "synthetic", null))
        WebLaunch.prepare(Pairing(a, null, null))
        check(WebLaunch.resolve(a, ticket, saved)?.pairToken == null)
        check(WebLaunch.resolve(a, ticket, setOf(b)) == null)
        check(WebLaunch.resolve(a + "/mobile/?pair=x", null, saved) == null)
        check(WebLaunch.resolve("file:///mobile/", null, saved) == null)
    }

    @Test fun onlyPlainSameServerIntentKeepsLiveDocument() {
        check(WebLaunch.keep(a, Pairing(a, null, null)))
        check(!WebLaunch.keep(a, Pairing(a, "new", null)))
        check(!WebLaunch.keep(a, Pairing(b, null, null)))
    }
}
