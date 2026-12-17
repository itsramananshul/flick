package dev.flick.android

import android.os.SystemClock
import android.view.accessibility.AccessibilityNodeInfo
import kotlinx.coroutines.delay

/** What [PhoneCommandRunner] needs from Flick's windows while it acts. */
interface ActingSurface {
    /** Flies the cursor to where Flick is about to act, and returns once it has landed. */
    suspend fun flyCursorQuicklyTo(target: ScreenPoint, label: String?)

    /** Returns once Flick's own cursor and caption have stopped moving, so a look at the screen shows only the app changing. */
    suspend fun waitUntilFlickIsStill()

    /** Runs [action] with the bubble out of the way, so Flick's own touches aren't taken for the user's. */
    suspend fun <T> actAsFlick(action: suspend () -> T): T

    /** Parts of the screen that move by themselves while Flick works (the bubble). */
    fun flickOwnScreenAreas(): List<ScreenFraction>

    /** Stops Flick's own animations until [moveFreely], so only the app's changes are measured. */
    fun holdStill()

    fun moveFreely()

    /** Shows the confirmation card; true only when the user said "do it". */
    suspend fun askToConfirm(actionDescription: String): Boolean

    /** Full access mode: risky actions run without the confirmation card. */
    val isFullAccess: Boolean
}

/** What one turn's actions share. */
class TurnContext(
    val geometry: ScreenGeometry,
    val elementSnapshot: FlickAccessibilityService.ElementSnapshot?,
    /** Actions the user said no to in this task: never asked about twice. */
    val declinedActions: MutableSet<String>,
)

/** What happened, in words the model reads next turn, plus what Flick measured. */
data class ActionOutcome(
    val report: String,
    /** Null when the screen couldn't be compared. */
    val screenDifference: ScreenDifference? = null,
    /** Later commands of this turn were planned on a screen that's gone, or must not run. */
    val endsTurn: Boolean = false,
    /** Typing failed every way: list the keyboard's keys next turn so they can be tapped. */
    val wantsKeyboardKeys: Boolean = false,
)

/**
 * Carries out one device command on the phone: resolves "#N" against this
 * turn's element table, re-reads the node to refuse a stale target, puts
 * every tap and Enter through [ActionSafetyGate], acts (an accessibility
 * press first, a tap at the live position as the fallback), and measures
 * whether the screen visibly changed. It reports what really happened,
 * never what was hoped.
 */
class PhoneCommandRunner(
    private val accessibilityService: FlickAccessibilityService,
    private val appLauncher: AppLauncher,
    private val screenCaptureSession: ScreenCaptureSession,
    private val actingSurface: ActingSurface,
) {

    suspend fun run(command: FlickCommand.DeviceAction, turn: TurnContext): ActionOutcome = when (command) {
        is FlickCommand.Tap -> tap(command.target, turn, commandName = "tap", expectedLabel = command.expectedLabel)
        is FlickCommand.Type -> type(command, turn)
        FlickCommand.Enter -> pressEnter(turn)
        is FlickCommand.Focus -> focus(command.element, turn)
        is FlickCommand.Scroll -> {
            val directionName = command.direction.name.lowercase()
            // Flick's own swipe, so it isn't taken for the user grabbing the phone (which stops the task).
            val (scrolled, screenDifference) = measured { actingSurface.actAsFlick { accessibilityService.scroll(command.direction) } }
            ActionOutcome(
                report = if (scrolled) "scroll $directionName: done${effectOf(screenDifference)}" else "scroll $directionName: the swipe didn't go through",
                screenDifference = screenDifference,
                endsTurn = true,
            )
        }

        is FlickCommand.OpenApp -> {
            val (openedApp, screenDifference) = measured { appLauncher.open(command.appName) }
            ActionOutcome(
                report = openedApp?.let { "open \"${command.appName}\": opened ${it.label}${effectOf(screenDifference)}" }
                    ?: "open \"${command.appName}\": there's no app by that name on this phone",
                screenDifference = screenDifference,
                endsTurn = true,
            )
        }

        FlickCommand.Back -> {
            val (wentBack, screenDifference) = measured { accessibilityService.goBack() }
            ActionOutcome(
                report = if (wentBack) "back: done${effectOf(screenDifference)}" else "back: didn't work",
                screenDifference = screenDifference,
                endsTurn = true,
            )
        }

        FlickCommand.Home -> {
            val (wentHome, screenDifference) = measured { accessibilityService.goHome() }
            ActionOutcome(
                report = if (wentHome) "home: done${effectOf(screenDifference)}" else "home: didn't work",
                screenDifference = screenDifference,
                endsTurn = true,
            )
        }

        is FlickCommand.Wait -> {
            delay(command.millis)
            ActionOutcome(report = "wait ${command.millis}: waited", endsTurn = true)
        }
    }

    // region Targets

    private sealed interface ResolvedTarget {
        val screenPoint: ScreenPoint

        /** The element the action lands on, when the table knows it. */
        val element: ScreenElement?

        data class OnElement(
            override val element: ScreenElement,
            val node: AccessibilityNodeInfo,
            override val screenPoint: ScreenPoint,
        ) : ResolvedTarget

        data class AtPixel(
            val writtenTarget: CommandTarget.Pixel,
            override val screenPoint: ScreenPoint,
            override val element: ScreenElement?,
        ) : ResolvedTarget
    }

    /** A target to act on, or the outcome that explains why there is none. */
    private sealed interface Resolution {
        data class Found(val target: ResolvedTarget) : Resolution
        data class Unusable(val outcome: ActionOutcome) : Resolution
    }

    private suspend fun resolve(target: CommandTarget, turn: TurnContext, commandName: String): Resolution =
        when (target) {
            is CommandTarget.Pixel -> {
                val screenPoint = turn.geometry.toScreen(target.x, target.y)
                Resolution.Found(
                    ResolvedTarget.AtPixel(target, screenPoint, turn.elementSnapshot?.table?.smallestElementAt(screenPoint)),
                )
            }

            is CommandTarget.Element -> {
                val snapshot = turn.elementSnapshot
                val element = snapshot?.table?.element(target.number)
                if (snapshot == null || element == null) {
                    Resolution.Unusable(
                        ActionOutcome(
                            report = "$commandName #${target.number}: there's no #${target.number} in this turn's element list",
                            endsTurn = true,
                        ),
                    )
                } else {
                    // Re-read just before acting: a list that scrolled or a screen that moved on
                    // would otherwise turn "#12" into whatever sits there now.
                    val node = snapshot.nodeOf(element)
                    val liveState = accessibilityService.liveStateOf(node)
                    val staleReason = ElementFreshness.staleReason(element, liveState)
                    if (staleReason != null || liveState == null) {
                        Resolution.Unusable(
                            ActionOutcome(
                                report = "$commandName #${target.number}: stale_target, $staleReason. nothing was done; use the new element list",
                                endsTurn = true,
                            ),
                        )
                    } else {
                        val liveBounds = liveState.screenBounds
                        Resolution.Found(ResolvedTarget.OnElement(element, node, ScreenPoint(liveBounds.centerX, liveBounds.centerY)))
                    }
                }
            }
        }

    private fun describe(target: ResolvedTarget, commandName: String): String = when (target) {
        is ResolvedTarget.OnElement -> "$commandName #${target.element.number}${nameSuffix(target.element)}"
        is ResolvedTarget.AtPixel ->
            "$commandName ${target.writtenTarget.x.toInt()} ${target.writtenTarget.y.toInt()}" +
                (target.element?.let { " (on #${it.number}${nameSuffix(it)})" } ?: "")
    }

    private fun nameSuffix(element: ScreenElement): String = element.name?.let { " \"$it\"" } ?: " ${element.role}"

    /** For the confirmation card: what the user is asked about, in their words. */
    private fun confirmationText(target: ResolvedTarget): String =
        target.element?.let { element ->
            "tap " + (element.name?.let { "\"${withoutRoleSuffix(it)}\"" } ?: "this ${element.role}")
        } ?: "tap here"

    /** Samsung reads buttons out as "Send, Button"; the user only needs "Send". */
    private fun withoutRoleSuffix(name: String): String =
        name.replace(Regex(""",\s*(button|double tap to activate)\s*$""", RegexOption.IGNORE_CASE), "").ifBlank { name }

    // endregion

    // region Commands

    private suspend fun tap(
        target: CommandTarget,
        turn: TurnContext,
        commandName: String,
        expectedLabel: String? = null,
    ): ActionOutcome =
        when (val resolution = resolve(target, turn, commandName)) {
            is Resolution.Unusable -> resolution.outcome
            is Resolution.Found -> {
                val found = resolution.target
                val element = (found as? ResolvedTarget.OnElement)?.element
                if (element != null && expectedLabel != null && !TapLabelCheck.fits(expectedLabel, element.name, element.value)) {
                    ActionOutcome(
                        report = "$commandName #${element.number} \"$expectedLabel\": wrong_element, #${element.number} is" +
                            "${nameSuffix(element)}, not \"$expectedLabel\". nothing was done; find \"$expectedLabel\" in the element list",
                        endsTurn = true,
                    )
                } else {
                    tapResolved(found, turn, describe(found, commandName))
                }
            }
        }

    private suspend fun tapResolved(target: ResolvedTarget, turn: TurnContext, description: String): ActionOutcome {
        val layerAtPoint = turn.elementSnapshot?.table?.topWindowAt(target.screenPoint)?.layer
        val passwordFieldHasFocus = layerAtPoint == ElementLayer.Keyboard &&
            accessibilityService.focusedFieldFacts()?.isPassword == true
        val verdict = ActionSafetyGate.checkTap(target.element, layerAtPoint, passwordFieldHasFocus, confirmationText(target))
        gateOutcome(verdict, description, turn)?.let { return it }

        actingSurface.flyCursorQuicklyTo(target.screenPoint, target.element?.name)
        val (tapped, screenDifference) = measured {
            actingSurface.actAsFlick {
                val pressedNode = target is ResolvedTarget.OnElement && accessibilityService.click(target.node)
                pressedNode || accessibilityService.tap(target.screenPoint)
            }
        }
        return ActionOutcome(
            report = if (tapped) "$description: done${effectOf(screenDifference)}" else "$description: the tap didn't go through",
            screenDifference = screenDifference,
            endsTurn = !tapped || screenDifference?.isLarge == true,
        )
    }

    private suspend fun type(command: FlickCommand.Type, turn: TurnContext): ActionOutcome {
        val fieldTarget = command.field
        val description = if (fieldTarget == null) "type \"${command.text}\"" else "type #${fieldTarget.number} \"${command.text}\""

        val typingResult = if (fieldTarget == null) {
            measured { accessibilityService.typeText(null, command.text, FOCUSED_FIELD_WAIT_MILLIS) }
        } else {
            val resolvedTarget = when (val resolution = resolve(fieldTarget, turn, "type")) {
                is Resolution.Unusable -> return resolution.outcome
                is Resolution.Found -> resolution.target as ResolvedTarget.OnElement
            }
            if (resolvedTarget.element.isEditable) {
                actingSurface.flyCursorQuicklyTo(resolvedTarget.screenPoint, resolvedTarget.element.name)
                measured {
                    actingSurface.actAsFlick { accessibilityService.typeText(resolvedTarget.node, command.text, focusWaitMillis = 0) }
                }
            } else {
                // Not a field but what opens one, like a search icon: tap it (through the gate), then type into the field it brings up.
                val tapOutcome = tapResolved(resolvedTarget, turn, describe(resolvedTarget, "tap"))
                if (tapOutcome.endsTurn && tapOutcome.screenDifference?.isLarge != true) return tapOutcome
                measured { accessibilityService.typeText(null, command.text, OPENED_FIELD_WAIT_MILLIS) }
            }
        }

        val (typingOutcome, screenDifference) = typingResult
        return when (typingOutcome) {
            // Typing often fills the screen with suggestions; the "enter" planned after it still
            // applies to the same field, so typing never ends the turn on its own.
            is FlickAccessibilityService.TypingOutcome.Typed -> ActionOutcome(
                report = "$description: done, the field shows it",
                screenDifference = screenDifference,
            )

            FlickAccessibilityService.TypingOutcome.PasswordField -> ActionOutcome(
                report = "$description: refused, that's a password field. ask the user to type it themselves",
                endsTurn = true,
            )

            FlickAccessibilityService.TypingOutcome.NoTextField -> ActionOutcome(
                report = "$description: no text field had focus, so nothing was typed",
                endsTurn = true,
            )

            is FlickAccessibilityService.TypingOutcome.NotTaken -> ActionOutcome(
                report = "$description: nothing took the text (${typingOutcome.attempts.joinToString("; ")}). " +
                    "the keyboard's keys are in the element list now, so you can tap them one at a time, " +
                    "or ask the user to type it",
                screenDifference = screenDifference,
                endsTurn = true,
                wantsKeyboardKeys = true,
            )
        }
    }

    private suspend fun pressEnter(turn: TurnContext): ActionOutcome {
        val focusedField = accessibilityService.focusedFieldFacts()
            ?: return ActionOutcome(report = "enter: no text field has focus, so there was nothing to press enter in", endsTurn = true)
        val fieldName = focusedField.name?.let { "\"$it\"" } ?: "the text field"
        val verdict = ActionSafetyGate.checkEnter(focusedField, "press enter in $fieldName")
        gateOutcome(verdict, "enter in $fieldName", turn)?.let { return it }

        val (pressed, screenDifference) = measured { actingSurface.actAsFlick { accessibilityService.pressEnter() } }
        return ActionOutcome(
            report = if (pressed) {
                "enter in $fieldName: done${effectOf(screenDifference)}"
            } else {
                "enter in $fieldName: the field didn't take enter. the keyboard's keys are in the element list now, " +
                    "so you can tap its enter or search key"
            },
            screenDifference = screenDifference,
            endsTurn = true,
            wantsKeyboardKeys = !pressed,
        )
    }

    private suspend fun focus(target: CommandTarget.Element, turn: TurnContext): ActionOutcome {
        val resolvedTarget = when (val resolution = resolve(target, turn, "focus")) {
            is Resolution.Unusable -> return resolution.outcome
            is Resolution.Found -> resolution.target as ResolvedTarget.OnElement
        }
        val description = describe(resolvedTarget, "focus")
        actingSurface.flyCursorQuicklyTo(resolvedTarget.screenPoint, resolvedTarget.element.name)
        val (focused, screenDifference) = measured { accessibilityService.focus(resolvedTarget.node) }
        // The keyboard sliding up is a large change, but what comes next is typing into this very field.
        return ActionOutcome(
            report = if (focused) "$description: done${effectOf(screenDifference)}" else "$description: it wouldn't take focus",
            screenDifference = screenDifference,
            endsTurn = !focused,
        )
    }

    /** Null when the gate lets the action through; otherwise what to tell the model. */
    private suspend fun gateOutcome(verdict: SafetyVerdict, description: String, turn: TurnContext): ActionOutcome? =
        when (verdict) {
            SafetyVerdict.Allow -> null
            is SafetyVerdict.Refuse -> ActionOutcome(report = "$description: refused, ${verdict.reason}", endsTurn = true)
            is SafetyVerdict.Confirm -> when {
                verdict.actionDescription in turn.declinedActions -> ActionOutcome(
                    report = "$description: refused, the user already said no to this. don't try it again",
                    endsTurn = true,
                )

                actingSurface.isFullAccess -> null
                actingSurface.askToConfirm(verdict.actionDescription) -> null
                else -> {
                    turn.declinedActions += verdict.actionDescription
                    ActionOutcome(
                        report = "$description: the user said no, so nothing was done. don't try it again; tell them it's left for them",
                        endsTurn = true,
                    )
                }
            }
        }

    // endregion

    // region Measuring the effect

    /**
     * Runs [action] and compares a thumbnail of the screen from just before
     * with the one once the screen has settled (two looks in a row agree) or
     * [EFFECT_WAIT_MILLIS] have passed. Flick's cursor and caption stand
     * still meanwhile, and the bubble, which animates, is left out.
     */
    private suspend fun <T> measured(action: suspend () -> T): Pair<T, ScreenDifference?> {
        actingSurface.waitUntilFlickIsStill()
        actingSurface.holdStill()
        try {
            return measuredWhileStill(action)
        } finally {
            actingSurface.moveFreely()
        }
    }

    private suspend fun <T> measuredWhileStill(action: suspend () -> T): Pair<T, ScreenDifference?> {
        // Lets the still overlay reach the screen mirror before the "before" look.
        delay(FRAME_ARRIVAL_MILLIS)
        val thumbnailBefore = screenCaptureSession.currentThumbnail()
        val result = action()
        if (thumbnailBefore == null) return result to null

        val ignoredAreas = actingSurface.flickOwnScreenAreas()
        var differenceSoFar = ScreenDifference(changedCells = 0, comparedCells = 0)
        var previousThumbnail: ScreenThumbnail? = null
        val giveUpAtUptimeMillis = SystemClock.uptimeMillis() + EFFECT_WAIT_MILLIS
        while (SystemClock.uptimeMillis() < giveUpAtUptimeMillis) {
            delay(EFFECT_POLL_MILLIS)
            val currentThumbnail = screenCaptureSession.currentThumbnail() ?: break
            differenceSoFar = ScreenChange.compare(thumbnailBefore, currentThumbnail, ignoredAreas)
            val hasSettled = previousThumbnail?.let { !ScreenChange.compare(it, currentThumbnail, ignoredAreas).isVisible } == true
            if (differenceSoFar.isVisible && hasSettled) break
            previousThumbnail = currentThumbnail
        }
        return result to differenceSoFar
    }

    private fun effectOf(screenDifference: ScreenDifference?): String = when {
        screenDifference == null -> ""
        !screenDifference.isVisible -> ", but nothing visibly changed"
        screenDifference.isLarge -> ", and the screen changed a lot"
        else -> ", and the screen changed"
    }

    // endregion

    private companion object {
        const val FRAME_ARRIVAL_MILLIS = 50L
        const val EFFECT_POLL_MILLIS = 70L
        const val EFFECT_WAIT_MILLIS = 900L
        const val FOCUSED_FIELD_WAIT_MILLIS = 1_500L
        // A search icon often opens a whole new screen before its field gets focus.
        const val OPENED_FIELD_WAIT_MILLIS = 2_500L
    }
}
