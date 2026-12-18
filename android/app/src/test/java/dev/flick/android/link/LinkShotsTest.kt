package dev.flick.android.link

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import dev.flick.android.FlickHome
import dev.flick.android.FlickPalette
import java.io.File
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * Draws Settings → Link and the home chip to PNG, no device needed. Runs only when
 * FLICK_SHOTS_DIR is set, so an ordinary `gradle test` skips it:
 *
 *   FLICK_SHOTS_DIR=../docs/screenshots/link ./gradlew --no-daemon :app:testDebugUnitTest --tests '*LinkShotsTest'
 *
 * Sample desktops only (the phone pairs with computers); nothing is paired for real.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [30], qualifiers = "w411dp-h1100dp-xxhdpi")
class LinkShotsTest {
    @get:Rule val rule = createComposeRule()
    private val context: Context = ApplicationProvider.getApplicationContext()
    private val outDir: File? = System.getenv("FLICK_SHOTS_DIR")?.let(::File)

    private val pin = "ab".repeat(32)

    @Before fun only() {
        assumeTrue("set FLICK_SHOTS_DIR to render", outDir != null)
        outDir!!.mkdirs()
        context.getSharedPreferences("flick_link", Context.MODE_PRIVATE).edit().clear().commit()
        LinkIntents.clear()
    }

    /** Pairs sample desktops by writing the store's own preferences (the real save() needs the Keystore). */
    private fun seed(defaultId: String?) {
        val desktops = listOf(
            Triple("a1", "Studio PC", "windows"),
            Triple("b2", "MacBook", "mac"),
            Triple("c3", "Studio", "linux"),
        ).joinToString(",", "[", "]") { (id, name, kind) ->
            """{"id":"$id","name":"$name","kind":"$kind","hosts":["192.168.1.${20 + id.last().code % 9}"],"port":8767,"pin":"$pin"}"""
        }
        context.getSharedPreferences("flick_link", Context.MODE_PRIVATE).edit()
            .putString("desktops", desktops).putString("default_target", defaultId).commit()
    }

    private fun page() {
        rule.setContent {
            Column(
                Modifier.fillMaxSize().background(FlickPalette.pageBrush).padding(horizontal = 18.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) { LinkSection() }
        }
        rule.waitForIdle()
    }

    private fun shot(name: String) {
        rule.waitForIdle()
        val file = File(outDir, "$name.png")
        file.outputStream().use { rule.onRoot().captureToImage().asAndroidBitmap().compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
        println("shot ${file.path}")
    }

    @Test fun settingsLinkNoDevices() {
        page()
        shot("android-settings-link-empty")
    }

    @Test fun settingsLinkPairedDevices() {
        seed(defaultId = "b2")
        page()
        shot("android-settings-link-devices")
    }

    @Test fun settingsLinkPairing() {
        page()
        rule.onNodeWithText("Pair with a computer").performClick()
        shot("android-settings-link-pairing")
    }

    /** A desktop's QR code opened in Flick: address and code filled in, waiting for the tap. */
    @Test fun settingsLinkPairingFromQr() {
        val link = "flick://link/pair?h=192.168.1.24&p=8767&c=7K3MQ9XA4TDV8HWE&f=$pin&n=MacBook"
        LinkIntents.take(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
        page()
        shot("android-settings-link-pairing-from-qr")
    }

    @Test @Config(sdk = [30], qualifiers = "w411dp-h891dp-xxhdpi")
    fun homeChip() {
        rule.mainClock.autoAdvance = false
        rule.setContent {
            Column(Modifier.fillMaxSize().background(FlickPalette.pageBrush)) {
                FlickHome(
                    flickIsRunning = false, isStarting = false, setupIsComplete = true,
                    isAlwaysListening = true, isFullAccess = false, modelName = "gpt-6-luna",
                    onControlTap = {}, onOpenSettings = {}, linkTargetName = "MacBook",
                )
            }
        }
        rule.mainClock.advanceTimeBy(2_000)
        shot("android-home-chip")
    }

    @Test @Config(sdk = [30], qualifiers = "w411dp-h891dp-xxhdpi")
    fun homeNoChip() {
        rule.mainClock.autoAdvance = false
        rule.setContent {
            Column(Modifier.fillMaxSize().background(FlickPalette.pageBrush)) {
                FlickHome(
                    flickIsRunning = false, isStarting = false, setupIsComplete = true,
                    isAlwaysListening = true, isFullAccess = false, modelName = "gpt-6-luna",
                    onControlTap = {}, onOpenSettings = {},
                )
            }
        }
        rule.mainClock.advanceTimeBy(2_000)
        shot("android-home-no-chip")
    }
}
