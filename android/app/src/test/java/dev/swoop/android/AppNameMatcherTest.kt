package dev.swoop.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class AppNameMatcherTest {

    // "Google" comes first so that list order can't decide the tests below.
    private val installedApps = listOf(
        LaunchableApp("Google", "com.google.android.googlequicksearchbox"),
        LaunchableApp("Clock", "com.google.android.deskclock"),
        LaunchableApp("Clock Widgets", "com.example.clockwidgets"),
        LaunchableApp("Chrome", "com.android.chrome"),
        LaunchableApp("Maps", "com.google.android.apps.maps"),
        LaunchableApp("Play Store", "com.android.vending"),
        LaunchableApp("YT Music", "com.google.android.apps.youtube.music"),
    )

    private fun packageFor(requestedAppName: String) = AppNameMatcher.bestMatch(requestedAppName, installedApps)?.packageName

    @Test
    fun prefersTheExactNameAndThenTheShortestMatch() {
        assertEquals("com.google.android.deskclock", packageFor("clock"))
        assertEquals("com.google.android.deskclock", packageFor("Clock"))
        assertEquals("com.example.clockwidgets", packageFor("clock widgets"))
    }

    @Test
    fun matchesPartialAndLongerNames() {
        assertEquals("com.google.android.apps.youtube.music", packageFor("yt"))
        assertEquals("com.android.chrome", packageFor("google chrome"))
        assertEquals("com.google.android.apps.maps", packageFor("google maps"))
        assertEquals("com.android.vending", packageFor("google play store"))
        assertEquals("com.google.android.googlequicksearchbox", packageFor("google app"))
    }

    @Test
    fun returnsNothingWhenNoAppFits() {
        assertNull(packageFor("spotify"))
        assertNull(packageFor("roadmaps"))
        assertNull(packageFor("   "))
    }
}
