package com.benzi.manager

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReleaseUrlTest {
    private val root = "https://github.com/Theo-lzwk/benzi-manager/releases/"

    @Test fun acceptsReleasePagesAndApkDownloads() {
        for (suffix in listOf("", "latest", "tag/v1.0.0", "download/v1.0.0/app%20preview.apk")) {
            assertTrue(ReleaseUrl.allows(root + suffix))
        }
    }

    @Test fun rejectsForeignOriginsAndOtherPaths() {
        for (url in listOf(
            root.replace("https:", "http:"), root.replace("github.com", "github.com.example.org"),
            root.replace("github.com", "github.com@example.org"), root.replace("github.com", "github.com:444"),
            root.replace("Theo-lzwk", "other"), root.dropLast(1) + "-other/",
            "../issues", "javascript:alert(1)", root + "../issues", root + "%2e%2E%2fissues",
            root + "%252e%252e/issues", root + "..%5cissues", root + "%00", root + "%zz"
        )) assertFalse(ReleaseUrl.allows(url))
    }
}
