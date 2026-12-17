package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ActionSafetyGateTest {

    private fun element(safetyText: String, layer: ElementLayer = ElementLayer.App) = ScreenElement(
        number = 1,
        sourceIndex = 0,
        role = "button",
        name = safetyText.substringBefore(" | "),
        value = null,
        isEnabled = true,
        isChecked = null,
        isFocused = false,
        isEditable = false,
        isActionable = true,
        screenBounds = PixelBounds(0, 0, 100, 100),
        screenshotBounds = PixelBounds(0, 0, 53, 53),
        windowZOrder = 0,
        layer = layer,
        safetyText = safetyText,
    )

    @Test
    fun riskyActionsNeedTheUsersYes() {
        listOf(
            "Send", "send message", "Post", "Submit order", "Delete", "Remove from cart", "Pay now", "Buy",
            "Purchase", "Subscribe", "Transfer money", "Sign out", "Log out", "Uninstall", "Place order",
            "Checkout", "Unsubscribe", "Empty trash", "Factory reset", "Call",
        ).forEach { label -> assertTrue(label, ActionSafetyGate.isRisky(label)) }
    }

    @Test
    fun harmlessLookalikesPass() {
        listOf(
            "Postcard", "Payload", "Sent", "Deleted items", "Calls", "Call history", "Search", "7", "Add alarm",
            "Display", "PayPal balance", "Settings",
        ).forEach { label -> assertFalse(label, ActionSafetyGate.isRisky(label)) }
    }

    @Test
    fun hiddenCharactersAndViewIdsDontSneakPast() {
        assertTrue(ActionSafetyGate.isRisky("Se​nd"))
        // An unlabelled icon whose only name is its view id.
        assertTrue(ActionSafetyGate.isRisky("send button"))
    }

    @Test
    fun aTapOnARiskyElementAsksAndAPlainOneGoesThrough() {
        assertEquals(
            SafetyVerdict.Confirm("tap \"Send\""),
            ActionSafetyGate.checkTap(element("Send"), ElementLayer.App, passwordFieldHasFocus = false, actionDescription = "tap \"Send\""),
        )
        assertEquals(
            SafetyVerdict.Allow,
            ActionSafetyGate.checkTap(element("7"), ElementLayer.App, passwordFieldHasFocus = false, actionDescription = "tap \"7\""),
        )
        // A pixel tap on something the table doesn't know can't be classified.
        assertEquals(
            SafetyVerdict.Allow,
            ActionSafetyGate.checkTap(null, ElementLayer.App, passwordFieldHasFocus = false, actionDescription = "tap here"),
        )
    }

    @Test
    fun permissionPromptsAndPasswordKeyboardsAreNeverTouched() {
        assertTrue(
            ActionSafetyGate.checkTap(element("Allow", ElementLayer.PermissionPrompt), ElementLayer.PermissionPrompt, false, "tap \"Allow\"")
                is SafetyVerdict.Refuse,
        )
        assertTrue(ActionSafetyGate.checkTap(null, ElementLayer.PermissionPrompt, false, "tap here") is SafetyVerdict.Refuse)
        assertTrue(ActionSafetyGate.checkTap(null, ElementLayer.Keyboard, passwordFieldHasFocus = true, actionDescription = "tap here") is SafetyVerdict.Refuse)
        assertEquals(SafetyVerdict.Allow, ActionSafetyGate.checkTap(null, ElementLayer.Keyboard, passwordFieldHasFocus = false, actionDescription = "tap here"))
    }

    @Test
    fun enterAsksWhereItWouldSendOrSignIn() {
        fun field(names: String, isPassword: Boolean = false, enterSends: Boolean = false) =
            FocusedFieldFacts(names.substringBefore(" | "), names, isPassword, enterSends)

        assertEquals(SafetyVerdict.Allow, ActionSafetyGate.checkEnter(field("Search YouTube | search edit text"), "press enter"))
        assertEquals(SafetyVerdict.Allow, ActionSafetyGate.checkEnter(null, "press enter"))
        assertEquals(SafetyVerdict.Confirm("press enter"), ActionSafetyGate.checkEnter(field("Message"), "press enter"))
        assertEquals(SafetyVerdict.Confirm("press enter"), ActionSafetyGate.checkEnter(field("Add a comment"), "press enter"))
        assertEquals(SafetyVerdict.Confirm("press enter"), ActionSafetyGate.checkEnter(field("compose text"), "press enter"))
        assertEquals(SafetyVerdict.Confirm("press enter"), ActionSafetyGate.checkEnter(field("Password", isPassword = true), "press enter"))
        assertEquals(SafetyVerdict.Confirm("press enter"), ActionSafetyGate.checkEnter(field("Name", enterSends = true), "press enter"))
    }
}
