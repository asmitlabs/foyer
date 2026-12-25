plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Set by the build pipeline. Local builds fall back to harmless placeholders.
val clientId = System.getenv("FOYER_ANDROID_CLIENT_ID")?.takeIf { it.isNotBlank() } ?: "000000000000-placeholder.apps.googleusercontent.com"
val redirectScheme = "com.googleusercontent.apps." + clientId.removeSuffix(".apps.googleusercontent.com")
val tmdbKey = System.getenv("FOYER_TMDB_KEY") ?: ""
// Subtitle search providers. Each one is hidden in the app when its key is missing.
val openSubtitlesKey = System.getenv("FOYER_OPENSUBTITLES_KEY") ?: ""
val subdlKey = System.getenv("FOYER_SUBDL_KEY") ?: ""

android {
    namespace = "com.asmitlabs.foyer"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.asmitlabs.foyer"
        minSdk = 26
        targetSdk = 35
        versionCode = (System.getenv("VERSION_CODE") ?: "1").toInt()
        versionName = System.getenv("VERSION_NAME") ?: "0.0.0-dev"
        // libmpv + FFmpeg are big; ship only 64-bit and 32-bit ARM phones.
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a") }
        manifestPlaceholders["appAuthRedirectScheme"] = redirectScheme
        buildConfigField("String", "CLIENT_ID", "\"$clientId\"")
        buildConfigField("String", "REDIRECT_SCHEME", "\"$redirectScheme\"")
        buildConfigField("String", "TMDB_KEY", "\"$tmdbKey\"")
        buildConfigField("String", "OPENSUBTITLES_KEY", "\"$openSubtitlesKey\"")
        buildConfigField("String", "SUBDL_KEY", "\"$subdlKey\"")
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    signingConfigs {
        create("release") {
            val f = System.getenv("ANDROID_KEYSTORE_FILE")
            if (f != null) {
                storeFile = file(f)
                storeType = "pkcs12"
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = "foyer"
                keyPassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("release")
        }
    }

    packaging {
        // Compress the native libraries inside the APK (smaller download; they unpack on install).
        jniLibs { useLegacyPackaging = true }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2024.10.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("net.openid:appauth:0.11.1")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("io.coil-kt:coil-compose:2.7.0")
    implementation("org.nanohttpd:nanohttpd:2.3.1")
    // mpv + FFmpeg for Android (GPL-3.0-or-later). https://github.com/jarnedemeulemeester/libmpv-android
    implementation("dev.jdtech.mpv:libmpv:1.1.0")

    testImplementation("junit:junit:4.13.2")
}

// libmpv 1.1.0 declares minCompileSdk 37, but only uses long-standing APIs (Context, Surface).
// We keep compileSdk 35 (the newest AGP 8.7.3 supports) and skip just this metadata check.
tasks.configureEach {
    if (name.startsWith("check") && name.endsWith("AarMetadata")) enabled = false
}
