plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Tandem's website, built into the app (the phone follows a domain move by itself, see Account.where).
val tandemApi = (System.getenv("TANDEM_API_BASE") ?: "").trim().trimEnd('/').ifEmpty { "https://trytandem.vercel.app" }
// Set by CI: the build number, and the signing key for the release build.
val buildNumber = (System.getenv("BUILD_NUMBER") ?: "1").toIntOrNull() ?: 1
val keystore = System.getenv("ANDROID_KEYSTORE")?.takeIf { it.isNotBlank() && file(it).exists() }

android {
    buildFeatures { buildConfig = true }
    namespace = "app.tandem.android"
    compileSdk = 35
    defaultConfig {
        applicationId = "app.tandem.android"
        // Android 8 and later. Calls that need a newer Android are checked at run time (lint NewApi is an error).
        minSdk = 26
        targetSdk = 35
        versionCode = buildNumber
        versionName = "0.1.$buildNumber"
        buildConfigField("String", "TANDEM_API", "\"$tandemApi\"")
    }
    signingConfigs {
        if (keystore != null) create("tandem") {
            storeFile = file(keystore)
            storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("ANDROID_KEY_ALIAS") ?: "tandem"
            keyPassword = System.getenv("ANDROID_KEY_PASSWORD") ?: System.getenv("ANDROID_KEYSTORE_PASSWORD")
            // Every scheme, so every installer and Android version accepts the file.
            enableV1Signing = true
            enableV2Signing = true
            enableV3Signing = true
        }
    }
    buildTypes {
        getByName("debug") { buildConfigField("boolean", "TESTS", "true"); applicationIdSuffix = ".debug" }
        getByName("release") {
            buildConfigField("boolean", "TESTS", "false")
            if (keystore != null) signingConfig = signingConfigs.getByName("tandem")
        }
        // The test build at full speed: Android runs a debuggable app without optimizing it.
        create("demo") { initWith(getByName("debug")); isDebuggable = false; buildConfigField("boolean", "TESTS", "true"); matchingFallbacks += "debug" }
    }
    sourceSets { getByName("demo") { java.srcDir("src/debug/java"); manifest.srcFile("src/debug/AndroidManifest.xml") } }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    lint { checkReleaseBuilds = false; checkOnly += "NewApi"; error += "NewApi"; abortOnError = false; textReport = true; textOutput = file("build/lint-newapi.txt") }
}
dependencies {
    testImplementation("junit:junit:4.13.2")
}
