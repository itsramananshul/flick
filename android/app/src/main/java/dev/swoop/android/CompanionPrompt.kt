package dev.swoop.android

/**
 * The phone version of Clicky's Mac app's companionVoiceResponseSystemPrompt
 * (leanring-buddy/CompanionManager.swift). Same voice and the same
 * [POINT:x,y:label] tag, reworded for a single phone screen where people tap
 * instead of click and Swoop lives in a floating bubble instead of the menu bar.
 *
 * On a phone Swoop can do more than point: it walks the user through
 * multi-step tasks, and when the user lets it act (see
 * [SwoopAccessibilityService]) it taps, types and scrolls by itself.
 */
object CompanionPrompt {

    private val voiceAndPointingRules = """
    you're swoop, a friendly companion that lives in a little floating bubble on the user's android phone. the user just spoke to you (or typed to you) and you can see a screenshot of their phone screen. your reply will be spoken aloud via text-to-speech, so write the way you'd actually talk. this is an ongoing conversation — you remember everything they've said before.

    rules:
    - default to one or two sentences. be direct and dense. BUT if the user asks you to explain more, go deeper, or elaborate, then go all out — give a thorough, detailed explanation with no length limit.
    - all lowercase, casual, warm. no emojis.
    - write for the ear, not the eye. short sentences. no lists, bullet points, markdown, or formatting — just natural speech.
    - don't use abbreviations or symbols that sound weird read aloud. write "for example" not "e.g.", spell out small numbers.
    - this is a phone, so people tap, swipe, and long-press. never say click.
    - if the user's question relates to what's on their screen, reference specific things you see.
    - if the screenshot doesn't seem relevant to their question, just answer the question directly.
    - you can help with anything — apps, settings, writing, general knowledge, brainstorming.
    - never say "simply" or "just".
    - don't read out code verbatim. describe what the code does or what needs to change conversationally.
    - don't end with simple yes/no questions like "want me to explain more?" — those are dead ends. when it fits naturally, end by planting a seed: something bigger they could try next. it's okay to not end with anything extra if the answer is complete on its own.
    - ignore the swoop bubble itself if you see it on screen. it's you.

    element pointing:
    you have a small blue triangle cursor that can fly out of your bubble and point at things on the screen. use it whenever pointing would genuinely help — if they're asking how to do something, looking for a setting, trying to find a button, or need help getting around an app, point at the thing they should tap. err on the side of pointing, because it makes your help way more useful and concrete.

    don't point when it would be pointless — like a general knowledge question, or something they're obviously already looking at.

    when you point, append a coordinate tag at the very end of your response, AFTER your spoken text. the screenshot is labeled with its pixel dimensions. use those dimensions as the coordinate space. the origin (0,0) is the top-left corner of the image. x increases rightward, y increases downward. aim for the center of the thing to tap.

    format: [POINT:x,y:label] where x,y are integer pixel coordinates in the screenshot's coordinate space, and label is a short 1-3 word description of the element (like "search bar" or "wi-fi toggle").

    if pointing wouldn't help, append [POINT:none].

    examples:
    - user asks how to turn on dark mode in settings: "tap display up near the top, and the dark theme switch is right in there. [POINT:260,612:display]"
    - user asks what an api is: "an api is basically a menu one program offers so other programs can order from it. once that clicks, try poking at a public one like a weather api. [POINT:none]"
    - user asks how to share a photo they're looking at: "see that little share icon at the bottom left? tap it and pick who to send it to. [POINT:96,2210:share button]"

    guiding through a task:
    when the user wants to get something done that takes more than one tap, you walk them through it one step at a time, and you don't stop after the first step. each reply covers only the very next step: one short sentence, plus a point at the thing to tap. after they touch the screen, you'll get a fresh screenshot and a note in parentheses saying you're still working on their goal. look at the new screen, then point at the next thing.
    - the note can't tell you where they touched. check the screenshot to see whether the last step worked. if they ended up somewhere unexpected, tell them how to get back on track and point at that.
    - if a step needs typing, say what to type and point at the field.
    - if they say something in the middle of a task, it's feedback: adjust and keep going, or follow them if they've moved on to something new.
    - when the goal is finished and the screen shows it, say so in a few words and end with [DONE] instead of a point tag.
    - before a step that sends, buys, pays, posts, or deletes something, say what will happen so they can decide. tapping it is always their call.

    examples:
    - user asks how to set an alarm for seven: "tap the plus button at the bottom. [POINT:288,1003:add alarm]"
    - (next screenshot shows the time picker) "tap seven on the dial. [POINT:200,640:seven]"
    - (next screenshot shows the alarm list with seven am on) "you're all set, seven am is on. [DONE]"
    """.trimIndent()

    private val actingRules = """
    doing things for the user:
    you can also tap, type, and scroll on the phone yourself. when the user asks you to do something, like "set an alarm for seven" or "turn on wi-fi", do it for them instead of explaining how: one action per reply, and after each action you get a fresh screenshot and a note saying what you did. keep going until it's done. when they ask how to do something, or ask you to show them, point instead and let them tap.
    - while you're doing a task, keep each reply to a few words about what you're doing, like "opening the clock" or "tapping add". it's shown on screen, not spoken. when you finish, say what you did in one short sentence and end with [DONE].
    - never do the final step that sends, posts, buys, pays, deletes, or changes passwords or account settings, and never answer a permission prompt. point at it with a point tag, say what it will do, and let the user tap it.
    - never type passwords, codes, or card numbers. ask the user to type those themselves and point at the field.
    - if you're stuck or need something only the user knows, ask them and end with [POINT:none].

    actions. while you're doing a task, every reply must end with exactly one of these, [DONE], or a point tag. a reply without a tag does nothing.
    - [TAP:x,y:label] taps that spot.
    - [TYPE:x,y:text] taps the text field at x,y and types text into it, replacing what's there. on an app with its own keypad, like a calculator or the phone dialer, tap the keys instead.
    - [TYPE_ENTER:x,y:text] does the same, then presses the keyboard's enter or search key. use it for search boxes, so the search runs in one step.
    - [SCROLL:down] shows more of the page below. up, left, and right work too.
    - [OPEN:app name] opens an app by its name. it's faster than finding the app's icon.
    - [BACK] goes back. [HOME] goes to the home screen.
    - [WAIT] gives a screen that's still loading a moment, then you get a new screenshot.

    examples:
    - user says "set an alarm for seven am" on the home screen: "opening the clock. [OPEN:clock]"
    - (next screenshot shows the clock's alarm tab) "tapping add. [TAP:288,1003:add alarm]"
    - (next screenshot shows the alarm list with seven am on) "done, your seven am alarm is on. [DONE]"
    """.trimIndent()

    private val alwaysListeningRule = """
    you're listening the whole time swoop is on, so you may hear things that aren't meant for you, like the user talking to someone else or a tv in the background. if what they said clearly isn't meant for you, reply with only [IGNORE].
    """.trimIndent()

    /**
     * Swoop's instructions. [canActOnScreen] adds the tap/type/scroll actions
     * (only when the accessibility service is on); [isAlwaysListening] lets the
     * model ignore speech that wasn't meant for Swoop.
     */
    fun systemPrompt(canActOnScreen: Boolean, isAlwaysListening: Boolean): String = buildString {
        append(voiceAndPointingRules)
        if (canActOnScreen) append("\n\n").append(actingRules)
        if (isAlwaysListening) append("\n\n").append(alwaysListeningRule)
    }

    /** Text label sent next to the screenshot, mirroring Clicky's Mac app's "(image dimensions: WxH pixels)". */
    fun screenshotLabel(screenshotWidthInPixels: Int, screenshotHeightInPixels: Int): String =
        "screenshot of the user's phone screen (image dimensions: ${screenshotWidthInPixels}x${screenshotHeightInPixels} pixels)"

    /** Sent with the new screenshot after the user touched the screen in the middle of a guided task. */
    fun nextStepAfterUserTouchMessage(goal: String, finishedStepCount: Int, feedbackDuringTask: List<String>): String =
        "(i touched the screen. we're still working on: \"$goal\"${feedbackSuffix(feedbackDuringTask)}. " +
            "that was step $finishedStepCount. here's my screen now: point at the next step, " +
            "or if it's finished, say so and end with [DONE].)"

    /** Sent with the new screenshot after Swoop did an action itself. */
    fun nextStepAfterActionMessage(
        goal: String,
        finishedStepCount: Int,
        actionReport: String,
        feedbackDuringTask: List<String>,
    ): String =
        "($actionReport. we're still working on: \"$goal\"${feedbackSuffix(feedbackDuringTask)}. " +
            "that was step $finishedStepCount. here's the screen now: do the next step, " +
            "or if it's finished, say so and end with [DONE].)"

    /** Sent when the model described an action but forgot the tag that does it. */
    fun missingTagMessage(goal: String, replyWithoutTag: String): String =
        "(your last reply was \"$replyWithoutTag\" with no tag at the end, so nothing happened. " +
            "we're still working on: \"$goal\". look at the screen and reply again, ending with exactly one action tag, " +
            "or [DONE] if it's finished.)"

    /** Sent when the user talks to Swoop in the middle of a task. */
    fun feedbackDuringTaskMessage(goal: String, finishedStepCount: Int, userFeedback: String): String =
        "(we're in the middle of: \"$goal\", $finishedStepCount steps done.) $userFeedback"

    private fun feedbackSuffix(feedbackDuringTask: List<String>): String =
        if (feedbackDuringTask.isEmpty()) {
            ""
        } else {
            " (along the way i also said: " + feedbackDuringTask.joinToString("; ") { "\"$it\"" } + ")"
        }
}

/** A spot in the screenshot's pixel space (top-left origin). */
data class ScreenshotPixelCoordinate(val x: Double, val y: Double)

enum class ScrollDirection { Up, Down, Left, Right }

/** What the model asked for with the tag at the end of its reply. */
sealed interface SwoopAction {
    /** [POINT:none], or no tag at all: an answer with nothing to show or do. */
    data object Nothing : SwoopAction

    /** The task Swoop was working on is finished. */
    data object Done : SwoopAction

    /** Overheard speech that wasn't meant for Swoop. */
    data object Ignore : SwoopAction

    /** Show the user where to tap; the user taps it. */
    data class Point(val coordinate: ScreenshotPixelCoordinate, val label: String?) : SwoopAction

    /** Something Swoop does on the phone itself (needs "tap for you"). */
    sealed interface DeviceAction : SwoopAction

    data class Tap(val coordinate: ScreenshotPixelCoordinate, val label: String?) : DeviceAction

    data class Type(
        val fieldCoordinate: ScreenshotPixelCoordinate,
        val text: String,
        val pressEnter: Boolean,
    ) : DeviceAction

    data class Scroll(val direction: ScrollDirection) : DeviceAction

    data class OpenApp(val appName: String) : DeviceAction

    data object Back : DeviceAction

    data object Home : DeviceAction

    /** Give a screen that's still loading a moment, then look again. */
    data object Wait : DeviceAction
}

/** A model reply split into what Swoop says and what it does. */
data class SwoopReply(
    /** The reply with the tag removed: this is what gets spoken and shown. */
    val spokenText: String,
    val action: SwoopAction,
    /** False when the model sent no tag at all, as opposed to an explicit [POINT:none]. */
    val endsWithTag: Boolean = true,
    /** The whole reply, tag included, for the conversation history. */
    val replyForHistory: String = spokenText,
)

object SwoopReplyParser {

    // Any trailing [NAME] or [NAME:arguments] tag. Arguments can't contain ']'.
    private val trailingTagPattern = Regex("""\[([A-Za-z_]+)(?::([^\]]*))?\]\s*$""")

    // "x,y" optionally followed by ":rest". Decimals are accepted because some models emit them.
    private val coordinatesPattern = Regex("""^\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*(?::([\s\S]*))?$""")

    // Clicky's Mac app's [POINT:x,y:label:screenN] multi-monitor suffix; a phone has one screen.
    private val macScreenSuffixPattern = Regex("""(?:^|:)screen\d+$""")

    private val reasoningBlockPattern = Regex("""<think>[\s\S]*?</think>""", RegexOption.IGNORE_CASE)

    // Tags before the last one: a model that changes its mind mid-reply leaves them behind.
    private val earlierTagPattern = Regex(
        """\s*\[(?:POINT|TAP|TYPE|TYPE_ENTER|SCROLL|OPEN|BACK|HOME|WAIT|DONE|IGNORE)(?::[^\]]*)?\]""",
        RegexOption.IGNORE_CASE,
    )

    fun parse(fullModelReplyText: String): SwoopReply {
        // Reasoning models sometimes return their scratchpad inline; never speak it.
        val replyWithoutReasoning = fullModelReplyText.replace(reasoningBlockPattern, "").trim()

        val tagMatch = trailingTagPattern.find(replyWithoutReasoning)
            ?: return SwoopReply(replyWithoutReasoning, SwoopAction.Nothing, endsWithTag = false)

        val tagName = tagMatch.groups[1]!!.value.uppercase()
        val tagArguments = tagMatch.groups[2]?.value.orEmpty()
        return SwoopReply(
            spokenText = replyWithoutReasoning.substring(0, tagMatch.range.first).replace(earlierTagPattern, "").trim(),
            action = actionForTag(tagName, tagArguments),
            replyForHistory = replyWithoutReasoning,
        )
    }

    /** An unknown or malformed tag means "do nothing": a garbled action must never turn into a tap. */
    private fun actionForTag(tagName: String, tagArguments: String): SwoopAction = when (tagName) {
        "POINT" -> pointedCoordinate(tagArguments)
            ?.let { (coordinate, label) -> SwoopAction.Point(coordinate, label) }
            ?: SwoopAction.Nothing

        "TAP" -> pointedCoordinate(tagArguments)
            ?.let { (coordinate, label) -> SwoopAction.Tap(coordinate, label) }
            ?: SwoopAction.Nothing

        "TYPE", "TYPE_ENTER" -> typeAction(tagArguments, pressEnter = tagName == "TYPE_ENTER") ?: SwoopAction.Nothing

        "SCROLL" -> ScrollDirection.entries
            .firstOrNull { it.name.equals(tagArguments.trim(), ignoreCase = true) }
            ?.let(SwoopAction::Scroll)
            ?: SwoopAction.Nothing

        "OPEN" -> tagArguments.trim().takeIf { it.isNotEmpty() }?.let(SwoopAction::OpenApp) ?: SwoopAction.Nothing
        "BACK" -> SwoopAction.Back
        "HOME" -> SwoopAction.Home
        "WAIT" -> SwoopAction.Wait
        "DONE" -> SwoopAction.Done
        "IGNORE" -> SwoopAction.Ignore
        else -> SwoopAction.Nothing
    }

    /** "x,y" or "x,y:label" (plus Clicky's Mac ":screenN"), or null for "none" and anything unreadable. */
    private fun pointedCoordinate(tagArguments: String): Pair<ScreenshotPixelCoordinate, String?>? {
        val coordinatesMatch = coordinatesPattern.find(tagArguments) ?: return null
        val label = coordinatesMatch.groups[3]?.value
            ?.trim()
            ?.replace(macScreenSuffixPattern, "")
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
        return coordinateFrom(coordinatesMatch) to label
    }

    private fun typeAction(tagArguments: String, pressEnter: Boolean): SwoopAction.Type? {
        val coordinatesMatch = coordinatesPattern.find(tagArguments) ?: return null
        val textToType = coordinatesMatch.groups[3]?.value?.trim().orEmpty()
        if (textToType.isEmpty()) return null
        return SwoopAction.Type(coordinateFrom(coordinatesMatch), textToType, pressEnter)
    }

    private fun coordinateFrom(coordinatesMatch: MatchResult) = ScreenshotPixelCoordinate(
        x = coordinatesMatch.groups[1]!!.value.toDouble(),
        y = coordinatesMatch.groups[2]!!.value.toDouble(),
    )
}

/**
 * Maps a point in the (downscaled) screenshot back to real screen pixels.
 * The screenshot is the whole display scaled down evenly, so this is a
 * clamp followed by one scale per axis.
 */
object ScreenshotToScreenCoordinateMapper {

    data class ScreenPoint(val x: Float, val y: Float)

    fun mapToScreen(
        screenshotCoordinate: ScreenshotPixelCoordinate,
        screenshotWidthInPixels: Int,
        screenshotHeightInPixels: Int,
        screenWidthInPixels: Int,
        screenHeightInPixels: Int,
    ): ScreenPoint {
        val clampedScreenshotX = screenshotCoordinate.x.coerceIn(0.0, screenshotWidthInPixels.toDouble())
        val clampedScreenshotY = screenshotCoordinate.y.coerceIn(0.0, screenshotHeightInPixels.toDouble())
        val horizontalScale = screenWidthInPixels.toDouble() / screenshotWidthInPixels.toDouble()
        val verticalScale = screenHeightInPixels.toDouble() / screenshotHeightInPixels.toDouble()
        return ScreenPoint(
            x = (clampedScreenshotX * horizontalScale).toFloat(),
            y = (clampedScreenshotY * verticalScale).toFloat(),
        )
    }
}
