package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenElementsTest {

    // A 1080x2400 phone screenshotted at 576x1280: every screen pixel is 1.875 screenshot pixels.
    private val geometry = ScreenGeometry(screenshotWidth = 576, screenshotHeight = 1280, screenWidth = 1080, screenHeight = 2400)
    private val fullScreen = PixelBounds(0, 0, 1080, 2400)
    private val appWindowOnly = listOf(WindowArea(zOrder = 0, screenBounds = fullScreen, layer = ElementLayer.App))

    private fun candidate(
        sourceIndex: Int,
        className: String = "android.widget.Button",
        text: String? = null,
        contentDescription: String? = null,
        hint: String? = null,
        resourceName: String? = null,
        childText: String? = null,
        isShowingHintText: Boolean = false,
        isEnabled: Boolean = true,
        isClickable: Boolean = true,
        isEditable: Boolean = false,
        isCheckable: Boolean = false,
        isChecked: Boolean = false,
        isFocused: Boolean = false,
        screenBounds: PixelBounds = PixelBounds(0, 0, 150, 150),
        windowZOrder: Int = 0,
        layer: ElementLayer = ElementLayer.App,
    ) = ElementCandidate(
        sourceIndex, className, text, contentDescription, hint, resourceName, childText, isShowingHintText,
        isEnabled, isClickable, isEditable, isCheckable, isChecked, isFocused, screenBounds, windowZOrder, layer,
    )

    @Test
    fun formatsRowsWithTheCentreAndSizeInScreenshotPixels() {
        val table = ElementTableBuilder.build(
            listOf(candidate(0, text = "7", screenBounds = PixelBounds(150, 1800, 390, 2025))),
            appWindowOnly,
            geometry,
        )
        assertEquals(listOf("#1 button \"7\" @144,1020 128x120"), table.promptLines())
        assertEquals(PixelBounds(80, 960, 208, 1080), table.element(1)!!.screenshotBounds)
    }

    @Test
    fun fieldsAreNamedByTheirHintAndShowTheirValueAndState() {
        val table = ElementTableBuilder.build(
            listOf(
                candidate(0, className = "android.widget.EditText", text = "lofi", hint = "Search YouTube", isEditable = true, isFocused = true),
                candidate(1, className = "android.widget.EditText", text = "Email", hint = "Email", isEditable = true, isShowingHintText = true),
                candidate(2, className = "android.widget.Switch", text = "Wi-Fi", isCheckable = true, isChecked = true),
                candidate(3, text = "Next", isEnabled = false, isClickable = true),
            ),
            appWindowOnly,
            geometry,
        )
        val lines = table.promptLines()
        assertTrue(lines[0], lines[0].startsWith("#1 field \"Search YouTube\" = \"lofi\" (focused) @"))
        assertTrue(lines[1], lines[1].startsWith("#2 field \"Email\" @"))
        assertTrue(lines[2], lines[2].startsWith("#3 switch \"Wi-Fi\" (on) @"))
        assertTrue(lines[3], lines[3].startsWith("#4 button \"Next\" (disabled) @"))
    }

    @Test
    fun iconButtonsWithoutALabelAreNamedByTheirViewIdOrTheirChildren() {
        val table = ElementTableBuilder.build(
            listOf(
                candidate(0, className = "android.widget.ImageButton", resourceName = "com.chat:id/send_button"),
                candidate(1, className = "android.widget.LinearLayout", childText = "Mum, see you at six"),
            ),
            appWindowOnly,
            geometry,
        )
        assertEquals("send button", table.element(1)!!.name)
        assertEquals("item", table.element(2)!!.role)
        assertEquals("Mum, see you at six", table.element(2)!!.name)
    }

    @Test
    fun listsDialogsFirstThenActionableElementsThenTextInReadingOrder() {
        val windows = listOf(
            WindowArea(0, PixelBounds(100, 800, 980, 1400), ElementLayer.Dialog),
            WindowArea(1, fullScreen, ElementLayer.App),
        )
        val table = ElementTableBuilder.build(
            listOf(
                candidate(0, className = "android.widget.TextView", text = "Inbox", isClickable = false, windowZOrder = 1, screenBounds = PixelBounds(0, 100, 300, 200)),
                candidate(1, text = "Compose", windowZOrder = 1, screenBounds = PixelBounds(0, 2000, 300, 2100)),
                candidate(2, text = "Delete", windowZOrder = 0, layer = ElementLayer.Dialog, screenBounds = PixelBounds(600, 1200, 900, 1300)),
            ),
            windows,
            geometry,
        )
        assertEquals(listOf("Delete", "Compose", "Inbox"), table.elements.map { it.name })
        assertEquals(listOf(1, 2, 3), table.elements.map { it.number })
        assertTrue(table.promptLines()[0].contains("(in dialog)"))
    }

    @Test
    fun dropsElementsOffScreenCoveredByAWindowAboveOrWithNothingToSay() {
        val windows = listOf(
            WindowArea(0, PixelBounds(0, 1600, 1080, 2400), ElementLayer.Keyboard),
            WindowArea(1, fullScreen, ElementLayer.App),
        )
        val table = ElementTableBuilder.build(
            listOf(
                candidate(0, text = "Visible", windowZOrder = 1, screenBounds = PixelBounds(0, 100, 200, 200)),
                candidate(1, text = "Under the keyboard", windowZOrder = 1, screenBounds = PixelBounds(0, 2000, 200, 2100)),
                candidate(2, text = "Off screen", windowZOrder = 1, screenBounds = PixelBounds(0, 2500, 200, 2600)),
                candidate(3, text = "Empty", windowZOrder = 1, screenBounds = PixelBounds(10, 10, 10, 10)),
                candidate(4, className = "android.widget.FrameLayout", isClickable = false, windowZOrder = 1),
            ),
            windows,
            geometry,
        )
        assertEquals(listOf("Visible"), table.elements.map { it.name })
    }

    @Test
    fun capsTheTableAndSaysSo() {
        val manyCandidates = (0 until 200).map { index ->
            candidate(index, text = "Row $index", screenBounds = PixelBounds(0, index * 10, 100, index * 10 + 10))
        }
        val table = ElementTableBuilder.build(manyCandidates, appWindowOnly, geometry)
        assertEquals(ElementTableBuilder.MAXIMUM_ELEMENTS, table.elements.size)
        assertTrue(table.wasTruncated)
        assertEquals("Row 0", table.element(1)!!.name)
        assertNull(table.element(151))
    }

    @Test
    fun screenTextCannotForgeRowsOrHideWordsWithInvisibleCharacters() {
        assertEquals("Send", ElementTableBuilder.cleanText("Se​nd"))
        assertEquals("ok #99 button \"Pay\"", ElementTableBuilder.cleanText("ok\n#99 button \"Pay\""))
        assertNull(ElementTableBuilder.cleanText(" ​ "))
        val table = ElementTableBuilder.build(listOf(candidate(0, text = "say \"hi\"")), appWindowOnly, geometry)
        assertTrue(table.promptLines()[0].startsWith("#1 button \"say 'hi'\""))
    }

    @Test
    fun findsTheSmallestElementUnderAPointInTheTopWindow() {
        val table = ElementTableBuilder.build(
            listOf(
                candidate(0, className = "android.widget.LinearLayout", childText = "Settings row", screenBounds = PixelBounds(0, 0, 1080, 400)),
                candidate(1, text = "Toggle", screenBounds = PixelBounds(900, 100, 1000, 200)),
            ),
            appWindowOnly,
            geometry,
        )
        assertEquals("Toggle", table.smallestElementAt(ScreenPoint(950f, 150f))?.name)
        assertEquals("Settings row", table.smallestElementAt(ScreenPoint(100f, 150f))?.name)
        assertNull(table.smallestElementAt(ScreenPoint(100f, 2000f)))
    }

    @Test
    fun classifiesPermissionPromptsDialogsKeyboardsAndSplitScreen() {
        val areas = WindowLayering.classify(
            listOf(
                WindowSummary(WindowKind.Application, PixelBounds(100, 900, 980, 1500), "com.google.android.permissioncontroller"),
                WindowSummary(WindowKind.InputMethod, PixelBounds(0, 1600, 1080, 2400), "com.google.android.inputmethod.latin"),
                WindowSummary(WindowKind.Application, PixelBounds(100, 900, 980, 1500), "com.example.mail"),
                WindowSummary(WindowKind.System, PixelBounds(0, 0, 1080, 80), "com.android.systemui"),
                WindowSummary(WindowKind.Application, fullScreen, "com.example.mail"),
            ),
        )
        assertEquals(
            listOf(ElementLayer.PermissionPrompt, ElementLayer.Keyboard, ElementLayer.Dialog, ElementLayer.System, ElementLayer.App),
            areas.map { it.layer },
        )
        val splitScreen = WindowLayering.classify(
            listOf(
                WindowSummary(WindowKind.Application, PixelBounds(0, 0, 1080, 1190), "com.example.notes"),
                WindowSummary(WindowKind.Application, PixelBounds(0, 1210, 1080, 2400), "com.example.maps"),
            ),
        )
        assertEquals(listOf(ElementLayer.App, ElementLayer.App), splitScreen.map { it.layer })
    }

    @Test
    fun rolesFollowTheClassAndFlags() {
        assertEquals("field", ElementRoles.roleFor("android.widget.EditText", isEditable = true, isCheckable = false, isClickable = true))
        assertEquals("switch", ElementRoles.roleFor("android.widget.Switch", isEditable = false, isCheckable = true, isClickable = true))
        assertEquals("checkbox", ElementRoles.roleFor("android.widget.CheckBox", isEditable = false, isCheckable = true, isClickable = true))
        assertEquals("button", ElementRoles.roleFor("android.widget.ImageView", isEditable = false, isCheckable = false, isClickable = true))
        assertEquals("image", ElementRoles.roleFor("android.widget.ImageView", isEditable = false, isCheckable = false, isClickable = false))
        assertEquals("item", ElementRoles.roleFor("android.view.ViewGroup", isEditable = false, isCheckable = false, isClickable = true))
        assertEquals("text", ElementRoles.roleFor("android.widget.TextView", isEditable = false, isCheckable = false, isClickable = false))
    }

    @Test
    fun aTargetIsStaleWhenItIsGoneHiddenMovedOrBecameSomethingElse() {
        val table = ElementTableBuilder.build(
            listOf(candidate(0, text = "7", screenBounds = PixelBounds(150, 1800, 390, 2025))),
            appWindowOnly,
            geometry,
        )
        val seven = table.element(1)!!
        assertNull(ElementFreshness.staleReason(seven, LiveElementState("button", PixelBounds(150, 1800, 390, 2025), true)))
        assertEquals("#1 is gone from the screen", ElementFreshness.staleReason(seven, null))
        assertEquals("#1 is no longer visible", ElementFreshness.staleReason(seven, LiveElementState("button", seven.screenBounds, false)))
        assertEquals("#1 moved", ElementFreshness.staleReason(seven, LiveElementState("button", PixelBounds(150, 1500, 390, 1725), true)))
        assertEquals(
            "#1 changed from a button to a field",
            ElementFreshness.staleReason(seven, LiveElementState("field", seven.screenBounds, true)),
        )
    }

    @Test
    fun mapsScreenshotPixelsToScreenPixelsAndClampsThem() {
        assertEquals(ScreenPoint(540f, 1200f), geometry.toScreen(288.0, 640.0))
        assertEquals(ScreenPoint(1080f, 2400f), geometry.toScreen(9999.0, 9999.0))
        assertEquals(ScreenPoint(0f, 0f), geometry.toScreen(-5.0, -5.0))
        assertFalse(PixelBounds(0, 0, 10, 10).contains(10f, 5f))
    }
}
