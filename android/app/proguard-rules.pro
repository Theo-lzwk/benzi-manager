-keep class com.benzi.manager.BenziBridge { *; }
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
