// SPDX-License-Identifier: AGPL-3.0-only
plugins {
    id("com.android.application")
}

android {
    namespace = "dev.noflex.tv"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.noflex.tv.svelte"
        // Android TV's floor, and Media3's. The app itself runs in whatever system WebView the box has.
        minSdk = 23
        targetSdk = 36
        versionCode = 1
        versionName = "0.0.1"
    }

    sourceSets["main"].assets.srcDir("../../../dist/android")

    buildTypes {
        release {
            isMinifyEnabled = false
            // Signed by the debug key unless told otherwise, as flutter/android is.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("androidx.webkit:webkit:1.14.0")
    // Plays every stream: the WebView's <video> has no Dolby Vision on Android, and
    // never passes Dolby audio through. No extensions, so nothing native to build.
    implementation("androidx.media3:media3-exoplayer:1.11.1")
    implementation("androidx.media3:media3-exoplayer-hls:1.11.1")
    // Music's MediaSession: the remote's media keys and Google TV's now playing.
    implementation("androidx.media3:media3-session:1.11.1")
    testImplementation("junit:junit:4.13.2")
}
