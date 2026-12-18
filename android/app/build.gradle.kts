import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// Release signing: storeFile and keyAlias come from keystore.properties (next to settings.gradle.kts),
// which stays out of git. The two passwords come from varlock as RELEASE_STORE_PASSWORD and
// RELEASE_KEY_PASSWORD (run the build through `vl-sign <app>`), so they are never stored in plain text.
// Without them, assembleRelease still builds, just unsigned.
val releaseKeystoreProperties = rootProject.file("keystore.properties")
    .takeIf { it.exists() }
    ?.let { propertiesFile -> Properties().apply { propertiesFile.inputStream().use(::load) } }

fun releaseSecret(environmentName: String, propertyName: String): String? =
    System.getenv(environmentName)?.takeIf { it.isNotEmpty() }
        ?: releaseKeystoreProperties?.getProperty(propertyName)

val releaseStorePassword = releaseSecret("RELEASE_STORE_PASSWORD", "storePassword")
val releaseKeyPassword = releaseSecret("RELEASE_KEY_PASSWORD", "keyPassword")

// The app carries the repository's VERSION, like the Mac and Windows apps. versionCode is
// MAJOR * 1,000,000 + MINOR * 1,000 + PATCH, so 0.2.10 (2010) is above 0.2.9 (2009) and Android
// installs it as an update. scripts/release-android.sh checks both in the built APK.
val flickVersion: String = providers.fileContents(rootProject.layout.projectDirectory.file("../VERSION")).asText.get().trim()
val flickVersionCode: Int = Regex("""(\d{1,4})\.(\d{1,3})\.(\d{1,3})""").matchEntire(flickVersion)
    ?.destructured?.let { (major, minor, patch) -> major.toInt() * 1_000_000 + minor.toInt() * 1_000 + patch.toInt() }
    ?.takeIf { it in 1..2_100_000_000 }
    ?: error("VERSION says \"$flickVersion\", not MAJOR.MINOR.PATCH with MINOR and PATCH below 1000")

android {
    namespace = "dev.flick.android"
    // AndroidX core and Compose now require the Android 17 (API 37.2) SDK to compile against.
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        applicationId = "dev.flick.android"
        // Android 11+: WindowMetrics for real screen bounds and the
        // RecognitionService package-visibility rules this app relies on.
        minSdk = 30
        // Tested on Android 16 (API 36).
        targetSdk = 36
        versionCode = flickVersionCode
        versionName = flickVersion
        // Every phone with Android 11 or newer, and x86_64 for Chromebooks and emulators. The
        // speech library also brings 32-bit x86, which no such phone has.
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64") }
    }

    signingConfigs {
        if (releaseKeystoreProperties != null && releaseStorePassword != null && releaseKeyPassword != null) {
            create("release") {
                storeFile = file(releaseKeystoreProperties.getProperty("storeFile"))
                storePassword = releaseStorePassword
                keyAlias = releaseKeystoreProperties.getProperty("keyAlias")
                keyPassword = releaseKeyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release")
        }
        // Same as release (same package and key, so it installs over it) but keeps
        // info logs, for on-device testing only. Never shipped.
        create("qa") {
            initWith(getByName("release"))
            setProguardFiles(listOf(getDefaultProguardFile("proguard-android-optimize.txt")))
            matchingFallbacks += listOf("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    // Compressed in the APK: it is downloaded from GitHub, where nothing splits it per phone,
    // and the speech library alone is 30 MB uncompressed.
    packaging { jniLibs.useLegacyPackaging = true }

    testOptions {
        unitTests.isIncludeAndroidResources = true
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.kotlinx.coroutines.android)

    implementation(libs.vosk.android)
    implementation(libs.vosk.model.en)
    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    testImplementation(platform(libs.androidx.compose.bom))
    testImplementation(libs.androidx.compose.ui.test.junit4)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
}
