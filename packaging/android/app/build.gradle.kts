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
        manifestPlaceholders["appName"] = "Visora"
    }

    buildTypes {
        // A second app beside the release, so that both can stay on the phone.
        debug {
            applicationIdSuffix = ".Debug"
            manifestPlaceholders["appName"] = "Visora Debug"
        }
        // Signed with the debug key until releases are published, so that `just debug=0 android-app`
        // can install it.
        release {
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

dependencies {
    // The activity that android-activity's `game-activity` glue drives. Only its Java side:
    // android-activity brings its own native glue, so no prefab.
    implementation("androidx.games:games-activity:4.4.0")
    // The theme the activity needs, and edge-to-edge drawing before Android 15.
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.core:core:1.16.0")
    // The media session and its notification, shown by the system like MPRIS on Linux.
    implementation("androidx.media:media:1.7.0")
}
