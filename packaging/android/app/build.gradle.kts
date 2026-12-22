plugins {
    id("com.android.application")
}

android {
    namespace = "io.github.VisoraLab.Visora"
    compileSdk = 36
    // Strips the native library: the same NDK as the one cargo-ndk builds with.
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "io.github.VisoraLab.Visora"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "dev"
    }
}

dependencies {
    // The activity that android-activity's `game-activity` glue drives. Only its Java side:
    // android-activity brings its own native glue, so no prefab.
    implementation("androidx.games:games-activity:4.4.0")
    // The theme the activity needs, and edge-to-edge drawing before Android 15.
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.core:core:1.16.0")
}
