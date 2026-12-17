package dev.swoop.android

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** One app that shows up in the phone's app drawer. */
data class LaunchableApp(val label: String, val packageName: String)

/**
 * Opens an app by the name the AI uses ("clock", "chrome", "google maps"),
 * which is much faster than having it hunt for the icon on the home screen.
 */
class AppLauncher(private val context: Context) {

    /** Opens the best match for [requestedAppName]. Returns the app it opened, or null if none matched. */
    suspend fun open(requestedAppName: String): LaunchableApp? {
        // Loading every app's label goes through the package manager: keep it off the main thread.
        val matchedApp = withContext(Dispatchers.IO) {
            AppNameMatcher.bestMatch(requestedAppName, launchableApps())
        } ?: return null
        val launchIntent = context.packageManager.getLaunchIntentForPackage(matchedApp.packageName) ?: return null
        return try {
            // Allowed from the background because Swoop may draw over other apps.
            context.startActivity(launchIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            matchedApp
        } catch (activityNotFound: ActivityNotFoundException) {
            null
        }
    }

    private fun launchableApps(): List<LaunchableApp> {
        val packageManager = context.packageManager
        val launcherIntent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        return packageManager.queryIntentActivities(launcherIntent, 0).map { resolveInfo ->
            LaunchableApp(
                label = resolveInfo.loadLabel(packageManager).toString(),
                packageName = resolveInfo.activityInfo.packageName,
            )
        }
    }
}

object AppNameMatcher {

    private class Match(val app: LaunchableApp, val strength: Int, val tieBreak: Int, val labelLength: Int)

    /**
     * Exact name first, then a name that starts with the request ("maps" ->
     * "Maps"), then one containing it; shorter names win those ties, so
     * "clock" picks "Clock" over "Clock Widgets". Last comes a request that
     * contains a name as whole words: the name nearest the end wins, since
     * that's the app ("google maps" -> "Maps"), then the longer one
     * ("google play store" -> "Play Store", not "Google").
     */
    fun bestMatch(requestedAppName: String, apps: List<LaunchableApp>): LaunchableApp? {
        val requested = normalized(requestedAppName)
        if (requested.isEmpty()) return null
        return apps
            .mapNotNull { app -> match(app, requested) }
            .maxWithOrNull(compareBy<Match>({ it.strength }, { it.tieBreak }, { it.labelLength }))
            ?.app
    }

    private fun match(app: LaunchableApp, requested: String): Match? {
        val label = normalized(app.label)
        if (label.isEmpty()) return null
        return when {
            label == requested -> Match(app, strength = 4, tieBreak = 0, label.length)
            label.startsWith(requested) -> Match(app, strength = 3, tieBreak = -label.length, label.length)
            requested in label -> Match(app, strength = 2, tieBreak = -label.length, label.length)
            else -> Regex("""\b${Regex.escape(label)}\b""").findAll(requested).lastOrNull()
                ?.let { wordMatch -> Match(app, strength = 1, tieBreak = wordMatch.range.last, label.length) }
        }
    }

    private fun normalized(appName: String): String =
        appName.lowercase().filter { it.isLetterOrDigit() || it == ' ' }.trim().replace(Regex("""\s+"""), " ")
}
