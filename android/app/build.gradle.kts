plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// RIARS DJ for Android has versions of its own (android/CHANGELOG.md), apart from RIARS.
// The version code follows the name, so every release installs over the one before:
// 0.1.0 is 100, 1.2.3 is 10203.
val djVersion = (project.findProperty("riarsDjVersion") as String?)
    ?: error("riarsDjVersion is missing from android/gradle.properties")
val djVersionCode = djVersion.split(".").map { it.toInt() }
    .also { require(it.size == 3 && it.all { n -> n in 0..99 }) { "riarsDjVersion must be x.y.z, each 0 to 99" } }
    .let { (major, minor, patch) -> major * 10000 + minor * 100 + patch }

// The key of the published versions, given by the release workflow from the repository's
// secrets. Without it (pull requests, a build on your computer) the APK is signed with the
// throwaway debug key, and phones cannot update one to the other.
val releaseKeystore = System.getenv("RIARS_DJ_KEYSTORE")?.takeIf { it.isNotBlank() }

android {
    namespace = "com.riars.dj"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.riars.dj"
        minSdk = 26
        targetSdk = 35
        versionCode = djVersionCode
        versionName = djVersion
    }
    signingConfigs {
        if (releaseKeystore != null) {
            create("published") {
                storeFile = file(releaseKeystore)
                storeType = "PKCS12"
                storePassword = System.getenv("RIARS_DJ_KEYSTORE_PASSWORD")
                keyAlias = "riars-dj"
                keyPassword = System.getenv("RIARS_DJ_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            // Not debuggable, so nobody reads the password over USB.
            signingConfig = signingConfigs.findByName("published") ?: signingConfigs.getByName("debug")
        }
    }
    sourceSets["main"].res.srcDir("../../src-tauri/icons/android")
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}
