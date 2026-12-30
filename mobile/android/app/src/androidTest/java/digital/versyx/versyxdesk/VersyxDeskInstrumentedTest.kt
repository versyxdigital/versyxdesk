package digital.versyx.versyxdesk

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import digital.versyx.versyxdesk.audio.OboeNativeBridge
import digital.versyx.versyxdesk.core.ParsedVersyxUri
import digital.versyx.versyxdesk.vault.AndroidKeystoreCrypto
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * End-to-end Android instrumented test suite running on an API 34+ device/emulator with the real
 * native Rust UniFFI library (`libversyxdesk_mobile_core.so`), native Oboe C++ JNI audio library
 * (`libversyx_oboe.so`), real `AndroidKeystoreCrypto`, and live [MainActivity] Compose UI.
 */
@RunWith(AndroidJUnit4::class)
class VersyxDeskInstrumentedTest {

    @get:Rule
    val composeRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun nativeRustUniFfiCoreLoadsAndExposesLocalizationAndUriParser() {
        val app = InstrumentationRegistry.getInstrumentation()
            .targetContext
            .applicationContext as VersyxDeskApp

        val initializedVersion = app.coreBridge.initCore()
        val reportedVersion = app.coreBridge.coreVersion()
        assertTrue("initCore() should return non-blank version", initializedVersion.isNotBlank())
        assertEquals(initializedVersion, reportedVersion)

        val locales = app.coreBridge.i18nSupportedLocales("en")
        assertEquals("Expected all 12 VersyxDesk locales", 12, locales.size)
        val codes = locales.map { it.bcp47 }.toSet()
        assertTrue(codes.contains("en"))
        assertTrue(codes.contains("fr"))
        assertTrue(codes.contains("ja"))
        assertTrue(codes.contains("zh-CN"))
        assertTrue(codes.contains("ko"))

        val fp = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        val hostParsed = app.coreBridge.parseVersyxUri(
            "versyxdesk://pair?host=203.0.113.10&port=4685&name=DemoPC&token=VXD-DEMO-1234&fp=$fp",
        )
        assertTrue("Expected host pairing URI", hostParsed is ParsedVersyxUri.Host)
        val hostPairing = (hostParsed as ParsedVersyxUri.Host).pairing
        assertEquals("203.0.113.10", hostPairing.host)
        assertEquals(4685, hostPairing.port)
        assertEquals("DemoPC", hostPairing.name)
        assertEquals("VXD-DEMO-1234", hostPairing.token)
        assertEquals(fp, hostPairing.fingerprint)

        val companionParsed = app.coreBridge.parseVersyxUri(
            "versyxdesk://companion?host=198.51.100.7&port=4686&fp=$fp&token=VXDC-DEMO-ABCD&name=Desktop&v=1",
        )
        assertTrue("Expected companion pairing URI", companionParsed is ParsedVersyxUri.Companion)
        val companionPairing = (companionParsed as ParsedVersyxUri.Companion).pairing
        assertEquals("198.51.100.7", companionPairing.host)
        assertEquals(4686, companionPairing.port)
        assertEquals("VXDC-DEMO-ABCD", companionPairing.token)

        app.coreBridge.createOpusDecoder().use { decoder ->
            val plc = decoder.decodePlc()
            assertTrue("Opus PLC frame should yield stereo PCM samples", plc.isNotEmpty() && plc.size % 2 == 0)
        }
    }

    @Test
    fun nativeOboeAudioBridgeLoadsAndManagesRingBufferSafely() {
        assertTrue("libversyx_oboe.so must load natively on Android", OboeNativeBridge.isAvailable())
        val handle = OboeNativeBridge.nativeCreate()
        assertTrue("Oboe nativeCreate() must return non-zero handle", handle != 0L)
        try {
            OboeNativeBridge.nativeSetGain(handle, 0.75f)
            val stereoSamples = FloatArray(1920) { 0.1f }
            val written = OboeNativeBridge.nativeWritePcm(handle, stereoSamples, stereoSamples.size)
            assertEquals(1920, written)
            assertTrue(
                "Ring buffer should report queued stereo frames",
                OboeNativeBridge.nativeGetQueuedFrames(handle) > 0,
            )
            OboeNativeBridge.nativeFlush(handle)
        } finally {
            OboeNativeBridge.nativeDestroy(handle)
        }
    }

    @Test
    fun androidKeystoreCryptoEncryptsAndDecryptsRoundTrip() {
        val crypto = AndroidKeystoreCrypto(
            keyAlias = "digital.versyx.versyxdesk.instrumented.test.v1",
            requireBiometricAuth = false,
        )
        try {
            val plaintext = "versyxdesk-demo-keystore-roundtrip".toByteArray(Charsets.UTF_8)
            val envelope = crypto.encrypt(plaintext)
            assertNotNull(envelope)
            assertTrue(envelope.size > plaintext.size)
            val decrypted = crypto.decrypt(envelope)
            assertArrayEquals(plaintext, decrypted)
        } finally {
            crypto.resetKey()
        }
    }

    @Test
    fun mainActivityRendersMissionControlSheetsLanguagePickerAndCompanionTab() {
        // Wait for async DataStore + AndroidKeyStore vault startup to unlock Mission Control.
        composeRule.waitUntil(timeoutMillis = 15_000L) {
            composeRule.onAllNodesWithTag("mc_add_target_btn").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("mc_add_target_btn").assertIsDisplayed()

        // Open and dismiss Add Windows PC sheet.
        composeRule.onNodeWithTag("mc_add_target_btn").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithText("Add Windows PC").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("Add Windows PC").assertIsDisplayed()
        composeRule.onNodeWithText("Cancel").performScrollTo().performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithText("Add Windows PC").fetchSemanticsNodes().isEmpty()
        }

        // Open Language Picker sheet, verify 12-locale rows render, and select System Default.
        composeRule.onNodeWithTag("mc_language_btn").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithTag("language_picker_sheet").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("lang_opt_en").assertExists()
        composeRule.onNodeWithTag("lang_opt_ja").assertExists()
        composeRule.onNodeWithTag("lang_opt_system").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithTag("language_picker_sheet").fetchSemanticsNodes().isEmpty()
        }

        // Switch to Co-Pilot Companion tab and back to Mission Control.
        composeRule.onNodeWithTag("nav_tab_companion").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithTag("companion_home_screen").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("companion_home_screen").assertIsDisplayed()

        composeRule.onNodeWithTag("nav_tab_mission_control").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithTag("mc_add_target_btn").fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("mc_add_target_btn").assertIsDisplayed()
    }
}
