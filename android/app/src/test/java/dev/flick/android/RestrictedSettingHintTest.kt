package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/** A downloaded APK meets Android's restricted settings: the step that is blocked says what to do. */
class RestrictedSettingHintTest {

    @Test
    fun eachStepExplainsTheBlockOnlyWhereAndroidHasIt() {
        assertNull(restrictedSettingHint(SetupStep.TapForYou, sdk = 32))
        assertNotNull(restrictedSettingHint(SetupStep.TapForYou, sdk = 33))
        assertNull(restrictedSettingHint(SetupStep.FloatOverApps, sdk = 34))
        assertNotNull(restrictedSettingHint(SetupStep.FloatOverApps, sdk = 35))
    }

    @Test
    fun noOtherStepIsRestricted() {
        val restricted = SetupStep.entries.filter { restrictedSettingHint(it, sdk = 36) != null }
        assertEquals(listOf(SetupStep.FloatOverApps, SetupStep.TapForYou), restricted)
    }
}
