-keep class com.benzi.manager.BenziBridge { *; }
-keep class com.benzi.manager.QrScanActivity { *; }
-keep class com.journeyapps.barcodescanner.** { *; }
-keep class com.google.zxing.** { *; }
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
