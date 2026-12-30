package digital.versyx.versyxdesk.keymap

import digital.versyx.versyxdesk.core.MobileCoreBridge
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream

@Serializable
private data class PersistedKeymapStoreFile(
    val version: Int = 1,
    val profiles: List<KeymapProfile> = emptyList(),
)

/**
 * Local storage for portable Virtual Gaming Keymap profiles (`keymap_profiles.json` inside private
 * app storage). Seeds the 3 built-in presets (`FPS / Shooter`, `Action / RPG`, `3D / CAD / Blender`)
 * from `versyxdesk-mobile-core`, validates every save/import through Rust's canonical schema
 * validator, and supports per-host automatic profile resolution plus JSON export/import.
 */
class KeymapProfileStore(
    private val storageDir: File,
    private val coreBridge: MobileCoreBridge,
) {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        prettyPrint = false
    }
    private val lock = Any()
    private val storeFile: File get() = File(storageDir, STORE_FILENAME)

    private val _profiles = MutableStateFlow<List<KeymapProfile>>(emptyList())
    val profiles: StateFlow<List<KeymapProfile>> = _profiles.asStateFlow()

    init {
        reload()
    }

    fun reload() {
        synchronized(lock) {
            val loaded = readFromDiskLocked()
            val merged = ensureBuiltInPresets(loaded)
            _profiles.value = merged
        }
    }

    fun profileForHost(hostId: String?, preferredProfileId: String?): KeymapProfile {
        val list = _profiles.value.ifEmpty { ensureBuiltInPresets(emptyList()) }
        if (!hostId.isNullOrBlank()) {
            list.firstOrNull { it.hostId == hostId }?.let { return it }
        }
        if (!preferredProfileId.isNullOrBlank()) {
            list.firstOrNull { it.id == preferredProfileId }?.let { return it }
        }
        return list.first()
    }

    fun saveProfile(profile: KeymapProfile): Result<KeymapProfile> = synchronized(lock) {
        runCatching {
            val validated = coreBridge.validateKeymapProfile(profile)
            val next = _profiles.value.toMutableList()
            val idx = next.indexOfFirst { it.id == validated.id }
            if (idx >= 0) {
                next[idx] = validated
            } else {
                next.add(validated)
            }
            persistLocked(next)
            _profiles.value = next.toList()
            validated
        }
    }

    fun deleteProfile(profileId: String): Result<Unit> = synchronized(lock) {
        runCatching {
            if (BUILT_IN_PRESET_IDS.contains(profileId)) {
                throw IllegalArgumentException("Built-in presets cannot be deleted.")
            }
            val next = _profiles.value.filterNot { it.id == profileId }
            persistLocked(next)
            _profiles.value = next
        }
    }

    fun importProfileJson(rawJson: String): Result<KeymapProfile> = synchronized(lock) {
        runCatching {
            val imported = coreBridge.importKeymapProfileJson(rawJson)
            saveProfile(imported).getOrThrow()
        }
    }

    fun exportProfileJson(profile: KeymapProfile): Result<String> = runCatching {
        coreBridge.exportKeymapProfileJson(profile)
    }

    private fun ensureBuiltInPresets(existing: List<KeymapProfile>): List<KeymapProfile> {
        val presets = runCatching { coreBridge.defaultKeymapPresets() }.getOrDefault(emptyList())
        val byId = LinkedHashMap<String, KeymapProfile>()
        presets.forEach { byId[it.id] = it }
        existing.forEach { byId[it.id] = it }
        return byId.values.toList()
    }

    private fun readFromDiskLocked(): List<KeymapProfile> {
        if (!storeFile.exists()) return emptyList()
        return runCatching {
            val raw = storeFile.readText(Charsets.UTF_8)
            json.decodeFromString(PersistedKeymapStoreFile.serializer(), raw).profiles
        }.getOrDefault(emptyList())
    }

    private fun persistLocked(profiles: List<KeymapProfile>) {
        if (!storageDir.exists()) storageDir.mkdirs()
        val payload = json.encodeToString(
            PersistedKeymapStoreFile.serializer(),
            PersistedKeymapStoreFile(version = 1, profiles = profiles),
        )
        val tmp = File(storageDir, "$STORE_FILENAME.tmp")
        FileOutputStream(tmp).use { fos ->
            fos.write(payload.toByteArray(Charsets.UTF_8))
            fos.flush()
            fos.fd.sync()
        }
        if (!tmp.renameTo(storeFile)) {
            storeFile.writeText(payload, Charsets.UTF_8)
            tmp.delete()
        }
    }

    companion object {
        const val STORE_FILENAME = "keymap_profiles.json"
        const val MAX_KEYMAP_JSON_BYTES = 256 * 1024
        val BUILT_IN_PRESET_IDS = setOf(
            "preset-fps-shooter",
            "preset-action-rpg",
            "preset-3d-cad",
        )

        /** Reads a bounded UTF-8 keymap JSON stream (`<= 256 KiB`) preventing OOM on arbitrary SAF picks. */
        fun readBoundedUtf8(input: InputStream, maxBytes: Int = MAX_KEYMAP_JSON_BYTES): String {
            val out = ByteArrayOutputStream()
            val buf = ByteArray(16 * 1024)
            var total = 0
            while (true) {
                val read = input.read(buf)
                if (read <= 0) break
                total += read
                if (total > maxBytes) {
                    throw IllegalArgumentException(
                        "Keymap profile exceeds maximum allowed size of ${maxBytes / 1024} KiB.",
                    )
                }
                out.write(buf, 0, read)
            }
            return out.toByteArray().toString(Charsets.UTF_8)
        }
    }
}
