package digital.versyx.versyxdesk.core

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

private val Context.versyxPrefsDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "versyxdesk_ui_prefs",
)

enum class MobileInputMode {
    TRACKPAD,
    DIRECT_TOUCH;

    fun displayLabel(): String = when (this) {
        TRACKPAD -> L10n.tr("mobile.input.trackpad", "Trackpad")
        DIRECT_TOUCH -> L10n.tr("mobile.input.direct_touch", "Direct Touch")
    }
}

data class AppUiPreferences(
    val groupByTag: Boolean = false,
    val defaultScaleMode: ViewportScaleMode = ViewportScaleMode.FIT,
    val defaultInputMode: MobileInputMode = MobileInputMode.TRACKPAD,
    val showTelemetryHud: Boolean = true,
    val showFloatingMouse: Boolean = false,
    val lowBandwidthCellularAbr: Boolean = true,
    val biometricLockEnabled: Boolean = false,
    val lockOnBackground: Boolean = false,
    val disconnectOnLock: Boolean = true,
    val autoLockTimeoutMinutes: Int = 5,
    val languageTag: String = "system",
    val floatingMouseXFraction: Float = 0.06f,
    val floatingMouseYFraction: Float = 0.68f,
    val menuHandleRightEdge: Boolean = true,
    val menuHandleYFraction: Float = 0.35f,
    val activeKeymapProfileId: String? = null,
    val keymapOverlayEnabled: Boolean = false,
    val clipboardAutoSync: Boolean = true,
    val hardwarePointerCapturePreferred: Boolean = true,
    val controllerRumbleEnabled: Boolean = true,
    val companionNotificationsEnabled: Boolean = true,
)

/**
 * Non-secret UI preferences persisted in Android Jetpack DataStore.
 * Strictly NEVER stores host passwords, access tokens, Companion device tokens, SSH keys,
 * or backup passphrases.
 */
class AppPreferencesStore(private val context: Context) {

    private object Keys {
        val GROUP_BY_TAG = booleanPreferencesKey("group_by_tag")
        val DEFAULT_SCALE_MODE = stringPreferencesKey("default_scale_mode")
        val DEFAULT_INPUT_MODE = stringPreferencesKey("default_input_mode")
        val SHOW_TELEMETRY_HUD = booleanPreferencesKey("show_telemetry_hud")
        val SHOW_FLOATING_MOUSE = booleanPreferencesKey("show_floating_mouse")
        val LOW_BANDWIDTH_ABR = booleanPreferencesKey("low_bandwidth_abr")
        val BIOMETRIC_LOCK_ENABLED = booleanPreferencesKey("biometric_lock_enabled")
        val LOCK_ON_BACKGROUND = booleanPreferencesKey("lock_on_background")
        val DISCONNECT_ON_LOCK = booleanPreferencesKey("disconnect_on_lock")
        val AUTO_LOCK_MINUTES = intPreferencesKey("auto_lock_minutes")
        val LANGUAGE_TAG = stringPreferencesKey("language_tag")
        val FLOATING_MOUSE_X = floatPreferencesKey("floating_mouse_x")
        val FLOATING_MOUSE_Y = floatPreferencesKey("floating_mouse_y")
        val MENU_HANDLE_RIGHT = booleanPreferencesKey("menu_handle_right")
        val MENU_HANDLE_Y = floatPreferencesKey("menu_handle_y")
        val ACTIVE_KEYMAP_PROFILE_ID = stringPreferencesKey("active_keymap_profile_id")
        val KEYMAP_OVERLAY_ENABLED = booleanPreferencesKey("keymap_overlay_enabled")
        val CLIPBOARD_AUTO_SYNC = booleanPreferencesKey("clipboard_auto_sync")
        val HARDWARE_POINTER_CAPTURE = booleanPreferencesKey("hardware_pointer_capture")
        val CONTROLLER_RUMBLE = booleanPreferencesKey("controller_rumble")
        val COMPANION_NOTIFICATIONS = booleanPreferencesKey("companion_notifications")
    }

    val preferencesFlow: Flow<AppUiPreferences> = context.versyxPrefsDataStore.data.map { p ->
        AppUiPreferences(
            groupByTag = p[Keys.GROUP_BY_TAG] ?: false,
            defaultScaleMode = p[Keys.DEFAULT_SCALE_MODE]
                ?.let { runCatching { ViewportScaleMode.valueOf(it) }.getOrNull() }
                ?: ViewportScaleMode.FIT,
            defaultInputMode = p[Keys.DEFAULT_INPUT_MODE]
                ?.let { runCatching { MobileInputMode.valueOf(it) }.getOrNull() }
                ?: MobileInputMode.TRACKPAD,
            showTelemetryHud = p[Keys.SHOW_TELEMETRY_HUD] ?: true,
            showFloatingMouse = p[Keys.SHOW_FLOATING_MOUSE] ?: false,
            lowBandwidthCellularAbr = p[Keys.LOW_BANDWIDTH_ABR] ?: true,
            biometricLockEnabled = p[Keys.BIOMETRIC_LOCK_ENABLED] ?: false,
            lockOnBackground = p[Keys.LOCK_ON_BACKGROUND] ?: false,
            disconnectOnLock = p[Keys.DISCONNECT_ON_LOCK] ?: true,
            autoLockTimeoutMinutes = p[Keys.AUTO_LOCK_MINUTES] ?: 5,
            languageTag = p[Keys.LANGUAGE_TAG] ?: "system",
            floatingMouseXFraction = (p[Keys.FLOATING_MOUSE_X] ?: 0.06f).coerceIn(0f, 0.9f),
            floatingMouseYFraction = (p[Keys.FLOATING_MOUSE_Y] ?: 0.68f).coerceIn(0.05f, 0.9f),
            menuHandleRightEdge = p[Keys.MENU_HANDLE_RIGHT] ?: true,
            menuHandleYFraction = (p[Keys.MENU_HANDLE_Y] ?: 0.35f).coerceIn(0.1f, 0.85f),
            activeKeymapProfileId = p[Keys.ACTIVE_KEYMAP_PROFILE_ID]?.takeIf { it.isNotBlank() },
            keymapOverlayEnabled = p[Keys.KEYMAP_OVERLAY_ENABLED] ?: false,
            clipboardAutoSync = p[Keys.CLIPBOARD_AUTO_SYNC] ?: true,
            hardwarePointerCapturePreferred = p[Keys.HARDWARE_POINTER_CAPTURE] ?: true,
            controllerRumbleEnabled = p[Keys.CONTROLLER_RUMBLE] ?: true,
            companionNotificationsEnabled = p[Keys.COMPANION_NOTIFICATIONS] ?: true,
        )
    }

    suspend fun setGroupByTag(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.GROUP_BY_TAG] = enabled }
    }

    suspend fun setDefaultScaleMode(mode: ViewportScaleMode) {
        context.versyxPrefsDataStore.edit { it[Keys.DEFAULT_SCALE_MODE] = mode.name }
    }

    suspend fun setDefaultInputMode(mode: MobileInputMode) {
        context.versyxPrefsDataStore.edit { it[Keys.DEFAULT_INPUT_MODE] = mode.name }
    }

    suspend fun setShowTelemetryHud(show: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.SHOW_TELEMETRY_HUD] = show }
    }

    suspend fun setShowFloatingMouse(show: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.SHOW_FLOATING_MOUSE] = show }
    }

    suspend fun setLowBandwidthAbr(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.LOW_BANDWIDTH_ABR] = enabled }
    }

    suspend fun updateVaultLockSettings(
        biometricEnabled: Boolean,
        lockOnBackground: Boolean,
        disconnectOnLock: Boolean,
        autoLockMinutes: Int,
    ) {
        context.versyxPrefsDataStore.edit {
            it[Keys.BIOMETRIC_LOCK_ENABLED] = biometricEnabled
            it[Keys.LOCK_ON_BACKGROUND] = lockOnBackground
            it[Keys.DISCONNECT_ON_LOCK] = disconnectOnLock
            it[Keys.AUTO_LOCK_MINUTES] = autoLockMinutes.coerceIn(0, 60)
        }
    }

    suspend fun setLanguageTag(tag: String) {
        context.versyxPrefsDataStore.edit { it[Keys.LANGUAGE_TAG] = tag }
    }

    suspend fun setFloatingMousePosition(xFraction: Float, yFraction: Float) {
        context.versyxPrefsDataStore.edit {
            it[Keys.FLOATING_MOUSE_X] = xFraction.coerceIn(0f, 0.9f)
            it[Keys.FLOATING_MOUSE_Y] = yFraction.coerceIn(0.05f, 0.9f)
        }
    }

    suspend fun setMenuHandlePosition(rightEdge: Boolean, yFraction: Float) {
        context.versyxPrefsDataStore.edit {
            it[Keys.MENU_HANDLE_RIGHT] = rightEdge
            it[Keys.MENU_HANDLE_Y] = yFraction.coerceIn(0.1f, 0.85f)
        }
    }

    suspend fun setActiveKeymapProfileId(profileId: String?) {
        context.versyxPrefsDataStore.edit {
            if (profileId.isNullOrBlank()) {
                it.remove(Keys.ACTIVE_KEYMAP_PROFILE_ID)
            } else {
                it[Keys.ACTIVE_KEYMAP_PROFILE_ID] = profileId
            }
        }
    }

    suspend fun setKeymapOverlayEnabled(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.KEYMAP_OVERLAY_ENABLED] = enabled }
    }

    suspend fun setClipboardAutoSync(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.CLIPBOARD_AUTO_SYNC] = enabled }
    }

    suspend fun setHardwarePointerCapturePreferred(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.HARDWARE_POINTER_CAPTURE] = enabled }
    }

    suspend fun setControllerRumbleEnabled(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.CONTROLLER_RUMBLE] = enabled }
    }

    suspend fun setCompanionNotificationsEnabled(enabled: Boolean) {
        context.versyxPrefsDataStore.edit { it[Keys.COMPANION_NOTIFICATIONS] = enabled }
    }
}
