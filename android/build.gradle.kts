plugins {
    id("com.android.application") version "8.8.0"
}

android {
    namespace = "dev.oxisync.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "dev.oxisync.app"
        minSdk = 28
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk {
            // 64-bit ABIs required by Google Play.
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    packaging {
        jniLibs {
            // Required for 16 KB page-size alignment on Android 15+ (Google Play mandate).
            useLegacyPackaging = false
        }
    }

    sourceSets {
        getByName("main") {
            manifest.srcFile("AndroidManifest.xml")
            java.srcDirs("src")
            jniLibs.srcDirs("jniLibs")
        }
    }
}
