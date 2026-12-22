pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "Visora"

// The application. Its native library is built by `just android-app`.
include(":app")
// The dev player. No recipe of the justfile builds its native library for now.
include(":play")
