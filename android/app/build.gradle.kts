import groovy.json.JsonSlurper

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val appVersion = providers.gradleProperty("appVersion").orNull ?: run {
    val config = rootProject.file("../app/src-tauri/tauri.conf.json")
    (JsonSlurper().parse(config) as Map<*, *>)["version"] as String
}
val parts = appVersion.split('.').map(String::toInt)
require(parts.size == 3 && parts[0] in 0..209999 && parts.drop(1).all { it in 0..99 })
val trial = providers.gradleProperty("benziTrial").orNull == "true"
val keyPath = System.getenv("ANDROID_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
fun requiredSecret(name: String) = System.getenv(name)?.takeIf { it.isNotBlank() }
    ?: error("缺少签名环境变量 $name")

android {
    namespace = "com.benzi.manager"
    compileSdk = 35
    defaultConfig {
        applicationId = "com.benzi.manager"
        manifestPlaceholders["appLabel"] = "本子管理器"
        minSdk = 26
        targetSdk = 35
        versionName = appVersion
        versionCode = parts[0] * 10000 + parts[1] * 100 + parts[2]
    }
    buildFeatures { buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    keyPath?.let { path ->
        signingConfigs.create("official") {
            storeFile = file(path)
            storePassword = requiredSecret("ANDROID_KEYSTORE_PASSWORD")
            keyAlias = requiredSecret("ANDROID_KEY_ALIAS")
            keyPassword = requiredSecret("ANDROID_KEY_PASSWORD")
        }
    }
    buildTypes {
        debug {
            if (trial) {
                applicationIdSuffix = ".trial"
                manifestPlaceholders["appLabel"] = "本子管理器试用"
                isDebuggable = false
            }
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfig = signingConfigs.findByName("official")
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
}
androidComponents {
    beforeVariants(selector().withBuildType("release")) { it.enable = keyPath != null }
}
kotlin { jvmToolchain(17) }

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("androidx.webkit:webkit:1.12.1")
    implementation("androidx.window:window:1.4.0")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    testImplementation("junit:junit:4.13.2")
}
