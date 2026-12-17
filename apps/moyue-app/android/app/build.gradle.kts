plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "org.moyue.moyue_app"
    // Compile against API 36 because file_selector_android requires it,
    // but opt the app into API 35 runtime behavior: targetSdk decides what
    // Android 14/15 installers and compatibility modes apply, and 35 is the
    // stable level this release is tested against. (The manifest's
    // platformBuildVersion is only a build stamp.)
    compileSdk = 36
    // NDK r28 builds native objects and libraries 16 KB-page aligned by
    // default. The prebuilt libmoyue_sdk_ffi.so in jniLibs is relinked with
    // `-Wl,-z,max-page-size=16384` as well.
    ndkVersion = "28.2.13676358"

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "org.moyue.moyue_app"
        minSdk = 24
        targetSdk = 35
        versionCode = flutter.versionCode
        versionName = flutter.versionName
        // This package is released for arm64 phones only. Without the
        // filter, stale plugin outputs for armeabi-v7a/x86_64 from earlier
        // builds leaked into the APK and made the badging advertise ABIs
        // whose Flutter/FFI libraries were missing.
        ndk {
            abiFilters += listOf("arm64-v8a")
        }
    }

    signingConfigs {
        // The release key is the standard debug key (this is a sideloaded
        // preview, not a store build), but sign with both JAR (v1) and APK
        // Signature Scheme v2. v2 alone made older/edge installers that
        // fall back to JAR verification report "no certificates".
        getByName("debug") {
            enableV1Signing = true
            enableV2Signing = true
            enableV3Signing = false
            enableV4Signing = false
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    packaging {
        jniLibs {
            // Keep the .so files uncompressed and 4 KB/16 KB aligned in the
            // APK; Android 15+ devices with 16 KB pages mmap them in place.
            useLegacyPackaging = false
            // Plugin AARs still carry stale 32-bit dartjni libraries from
            // older builds. Drop every non-arm64 directory so the package
            // advertises exactly the ABI whose complete library set it
            // contains.
            excludes += listOf(
                "lib/armeabi-v7a/**",
                "lib/armeabi/**",
                "lib/x86/**",
                "lib/x86_64/**",
                "lib/mips/**",
                "lib/mips64/**",
            )
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
