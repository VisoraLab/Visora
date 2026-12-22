plugins {
    id("com.android.application")
}

android {
    namespace = "io.github.VisoraLab.Visora.Play"
    compileSdk = 36
    // Strips the native library: the same NDK as the one cargo-ndk builds with.
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "io.github.VisoraLab.Visora.Play"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "dev"
    }
}
