package com.benzi.manager

import com.google.zxing.client.android.Intents
import org.junit.Assert.assertEquals
import org.junit.Test

class QrOptionsTest {
    @Test fun usesCustomScannerWithoutOrientationLockOrBeep() {
        val options = qrOptions()
        assertEquals(QrScanActivity::class.java, options.captureActivity)
        assertEquals(false, options.moreExtras[Intents.Scan.ORIENTATION_LOCKED])
        assertEquals(false, options.moreExtras[Intents.Scan.BEEP_ENABLED])
    }
}
