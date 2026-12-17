plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// The same version as the rest of RIARS.
val riarsVersion = Regex("""(?m)^version = "([^"]+)"""")
    .find(rootProject.file("../Cargo.toml").readText())!!.groupValues[1]

android {
    namespace = "com.riars.dj"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.riars.dj"
        minSdk = 26
        targetSdk = 35
        versionCode = (System.getenv("GITHUB_RUN_NUMBER") ?: "1").toInt()
        versionName = riarsVersion
    }
    buildTypes {
        release {
            // A test build: not debuggable, so nobody reads the password over USB, but
            // signed with a throwaway key. Publishing it needs a key of its own.
            signingConfig = signingConfigs.getByName("debug")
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
