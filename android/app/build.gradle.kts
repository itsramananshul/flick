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
        versionCode = 1
        versionName = "0.1.0"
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
