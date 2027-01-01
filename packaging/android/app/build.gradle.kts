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
        // Given by the justfile, from its `version`. Android refuses to replace an app with a lower
        // versionCode.
        versionCode = providers.gradleProperty("versionCode").getOrElse("1").toInt()
        versionName = providers.gradleProperty("versionName").getOrElse("dev")
        manifestPlaceholders["appName"] = "Visora"
    }

    androidResources {
        // Only the languages of the interface: the libraries have texts in many others, and Android
        // would choose one of those for a user whose next language is one of ours.
        localeFilters += rootDir.resolve("../../i18n").list()!!.sorted()
    }

    signingConfigs {
        // The key of the debug builds, kept in the repository with its password rather than made by
        // each computer: a build from any of them then replaces that of another on the phone.
        getByName("debug") {
            storeFile = file("debug.p12")
            storePassword = "visora-debug"
            keyAlias = "debug"
            keyPassword = storePassword
        }
        // The key of the releases, given by the CI (android.yml): a PKCS12 keystore, whose key has
        // the keystore's password. Without it, a release build fails; a debug build does not need it.
        create("release") {
            storeFile = providers.environmentVariable("VISORA_KEYSTORE").orNull?.let(::file)
            storePassword = providers.environmentVariable("VISORA_KEYSTORE_PASSWORD").orNull
            keyAlias = providers.environmentVariable("VISORA_KEY_ALIAS").orNull
            keyPassword = storePassword
            // Lets a later release move to a new key without breaking the updates.
            enableV3Signing = true
        }
        // The key of the nightly, kept in the repository with its password, so that anyone can
        // build it: only the link it is downloaded from says who made it.
        create("nightly") {
            storeFile = file("nightly.p12")
            storePassword = "visora-nightly"
            keyAlias = "nightly"
            keyPassword = storePassword
            enableV3Signing = true
        }
    }

    buildTypes {
        // A second app beside the release, so that both can stay on the phone, with a purple icon
        // (src/debug).
        debug {
            applicationIdSuffix = ".Debug"
            manifestPlaceholders["appName"] = "Visora Debug"
        }
        release {
            signingConfig = signingConfigs.getByName("release")
        }
        // A release build of the latest changes, as a third app with its own key and its yellow
        // icon (src/nightly). The justfile gives its versionCode, the time of its commit.
        create("nightly") {
            initWith(getByName("release"))
            applicationIdSuffix = ".Nightly"
            manifestPlaceholders["appName"] = "Visora Nightly"
            signingConfig = signingConfigs.getByName("nightly")
            matchingFallbacks += listOf("release")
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
    // The QR code scanner, for the id of a device: free, and without the services of Google.
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
}
