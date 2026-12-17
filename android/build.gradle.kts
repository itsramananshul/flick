// AGP 9 compiles Kotlin itself. Declaring the Kotlin plugin here (not applied)
// pins the Kotlin version so the Compose compiler plugin matches it.
plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
}
