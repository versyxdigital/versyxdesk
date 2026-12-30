package digital.versyx.versyxdesk.core

import kotlinx.serialization.Serializable
import java.util.UUID

@Serializable
enum class TargetProtocol {
    NATIVE,
    RDP,
    VNC;

    fun defaultPort(): Int = when (this) {
        NATIVE -> 4685
        RDP -> 3389
        VNC -> 5900
    }

    fun badgeLabel(): String = when (this) {
        NATIVE -> "NATIVE"
        RDP -> "RDP"
        VNC -> "VNC"
    }
}

@Serializable
enum class TransportMode {
    AUTO,
    QUIC,
    TCP;

    fun displayLabel(): String = when (this) {
        AUTO -> "Auto (QUIC + TCP)"
        QUIC -> "QUIC Only"
        TCP -> "TCP Only"
    }
}

@Serializable
enum class ActiveTransport {
    TCP,
    QUIC,
    SSH_TCP;

    fun badgeLabel(): String = when (this) {
        TCP -> "TCP"
        QUIC -> "QUIC"
        SSH_TCP -> "SSH"
    }
}

@Serializable
enum class RdpSecurityMode {
    ANY,
    NLA,
    TLS,
    RDP;
}

@Serializable
enum class SshAuthMode {
    PRIVATE_KEY,
    PASSWORD;
}

@Serializable
enum class TokenRoleKind {
    OWNER,
    SUPPORT_GUEST,
    AI_AGENT,
    VIEW_ONLY,
    CUSTOM;

    fun displayLabel(): String = when (this) {
        OWNER -> "Owner"
        SUPPORT_GUEST -> "Guest"
        AI_AGENT -> "AI Agent"
        VIEW_ONLY -> "View-Only"
        CUSTOM -> "Custom"
    }
}

@Serializable
data class SavedSshTunnel(
    val enabled: Boolean = false,
    val jumpHost: String = "",
    val jumpPort: Int = 22,
    val username: String = "",
    val authMethod: SshAuthMode = SshAuthMode.PRIVATE_KEY,
    val privateKeyPem: String? = null,
    val keyPassphrase: String? = null,
    val password: String? = null,
    val pinnedHostKeySha256: String? = null,
    val useKnownHosts: Boolean = false,
) {
    override fun toString(): String =
        "SavedSshTunnel(enabled=$enabled, jumpHost=$jumpHost, jumpPort=$jumpPort, " +
            "username=$username, authMethod=$authMethod, " +
            "privateKeyPem=${if (privateKeyPem != null) "[REDACTED]" else "null"}, " +
            "keyPassphrase=${if (keyPassphrase != null) "[REDACTED]" else "null"}, " +
            "password=${if (password != null) "[REDACTED]" else "null"}, " +
            "pinnedHostKeySha256=$pinnedHostKeySha256, useKnownHosts=$useKnownHosts)"
}

@Serializable
data class SavedTarget(
    val id: String = UUID.randomUUID().toString(),
    val name: String,
    val description: String? = null,
    val protocol: TargetProtocol = TargetProtocol.NATIVE,
    val hostname: String,
    val port: Int = protocol.defaultPort(),
    val username: String? = null,
    val password: String? = null,
    val domain: String? = null,
    val rdpSecurity: RdpSecurityMode = RdpSecurityMode.ANY,
    val ignoreCert: Boolean = false,
    val pinnedCertSha256: String? = null,
    val transportMode: TransportMode = TransportMode.AUTO,
    val macAddress: String? = null,
    val wolBroadcast: String? = null,
    val width: Int = 1920,
    val height: Int = 1080,
    val dpi: Int = 96,
    val enableAudio: Boolean = true,
    val sshTunnel: SavedSshTunnel? = null,
    val tags: List<String> = emptyList(),
    val advisoryRole: TokenRoleKind? = null,
    val advisoryExpiresAtUnix: Long? = null,
    val createdAtIso: String? = null,
    val updatedAtIso: String? = null,
) {
    fun hasSecrets(): Boolean =
        !password.isNullOrEmpty() ||
            !sshTunnel?.password.isNullOrEmpty() ||
            !sshTunnel?.privateKeyPem.isNullOrEmpty() ||
            !sshTunnel?.keyPassphrase.isNullOrEmpty()

    fun isTailscaleHost(): Boolean = isTailscaleCgnatIp(hostname)

    fun isAdvisoryExpired(nowEpochSec: Long = System.currentTimeMillis() / 1000L): Boolean =
        advisoryExpiresAtUnix != null && advisoryExpiresAtUnix <= nowEpochSec

    fun matchesQuery(rawQuery: String): Boolean {
        val q = rawQuery.trim().lowercase()
        if (q.isEmpty()) return true
        if (q.startsWith("#")) {
            val tagQuery = q.removePrefix("#")
            return tags.any { it.lowercase().contains(tagQuery) }
        }
        return name.lowercase().contains(q) ||
            (description?.lowercase()?.contains(q) == true) ||
            hostname.lowercase().contains(q) ||
            port.toString().contains(q) ||
            protocol.badgeLabel().lowercase().contains(q) ||
            tags.any { it.lowercase().contains(q) }
    }

    override fun toString(): String =
        "SavedTarget(id=$id, name=$name, protocol=$protocol, hostname=$hostname, port=$port, " +
            "username=$username, password=${if (password != null) "[REDACTED]" else "null"}, " +
            "pinnedCertSha256=$pinnedCertSha256, transportMode=$transportMode, " +
            "macAddress=$macAddress, sshTunnel=$sshTunnel, tags=$tags)"
}

/**
 * Paired desktop VersyxDesk AI Co-Pilot Companion Bridge stored inside the hardware-backed
 * Android Keystore `vault.vxdenc`. Strictly NEVER exported into portable `.vxdbackup` archives
 * (`AGENTS.md` §4.11).
 */
@Serializable
data class SavedCompanionBridge(
    val id: String = UUID.randomUUID().toString(),
    val name: String,
    val host: String,
    val port: Int = 4686,
    val pinnedCertSha256: String,
    val deviceToken: String,
    val deviceName: String? = null,
    val tunnelSshRecommended: Boolean = false,
    val sshTunnel: SavedSshTunnel? = null,
    val pairedAtIso: String? = null,
) {
    override fun toString(): String =
        "SavedCompanionBridge(id=$id, name=$name, host=$host, port=$port, " +
            "pinnedCertSha256=${pinnedCertSha256.take(12)}…, deviceToken=[REDACTED], " +
            "deviceName=$deviceName, tunnelSshRecommended=$tunnelSshRecommended, sshTunnel=$sshTunnel)"
}

@Serializable
data class CustomShortcutButton(
    val id: String,
    val label: String,
    val keys: List<String>,
    val description: String? = null,
)

@Serializable
data class VaultPayload(
    val version: Int = 2,
    val targets: List<SavedTarget> = emptyList(),
    val keyDeck: List<CustomShortcutButton> = emptyList(),
    val uiLanguage: String? = null,
    val companions: List<SavedCompanionBridge> = emptyList(),
) {
    override fun toString(): String =
        "VaultPayload(version=$version, targets=${targets.size}, keyDeck=${keyDeck.size}, " +
            "companions=${companions.size}, uiLanguage=$uiLanguage)"
}

enum class HostReachabilityState {
    UNKNOWN,
    ONLINE,
    SLEEPING,
    OFFLINE,
}

data class HostReachabilityInfo(
    val hostId: String,
    val state: HostReachabilityState,
    val latencyMs: Int? = null,
    val checkedAtMs: Long = 0L,
)

enum class DiscoveryKind {
    LAN,
    TAILSCALE,
}

data class DiscoveredTarget(
    val source: DiscoveryKind,
    val name: String,
    val hostname: String,
    val ip: String,
    val port: Int,
    val hostVersion: String? = null,
    val certFpPrefix: String? = null,
    val quicEnabled: Boolean = true,
    val online: Boolean = true,
    val hostReady: Boolean = true,
)

data class ParsedHostPairing(
    val host: String,
    val port: Int,
    val name: String? = null,
    val token: String? = null,
    val fingerprint: String? = null,
    val role: TokenRoleKind? = null,
    val expiresAtUnix: Long? = null,
) {
    fun isExpired(nowEpochSec: Long = System.currentTimeMillis() / 1000L): Boolean =
        expiresAtUnix != null && expiresAtUnix <= nowEpochSec

    override fun toString(): String =
        "ParsedHostPairing(host=$host, port=$port, name=$name, " +
            "token=${if (token != null) "[REDACTED]" else "null"}, " +
            "fingerprint=$fingerprint, role=$role, expiresAtUnix=$expiresAtUnix)"
}

data class ParsedCompanionPairing(
    val host: String,
    val port: Int,
    val fingerprint: String,
    val token: String,
    val name: String? = null,
    val device: String? = null,
    val version: Int = 1,
    val tunnelSsh: Boolean = false,
) {
    override fun toString(): String =
        "ParsedCompanionPairing(host=$host, port=$port, fingerprint=$fingerprint, " +
            "token=[REDACTED], name=$name, device=$device, version=$version, tunnelSsh=$tunnelSsh)"
}

sealed class ParsedVersyxUri {
    data class Host(val pairing: ParsedHostPairing) : ParsedVersyxUri()
    data class Companion(val pairing: ParsedCompanionPairing) : ParsedVersyxUri()
}

data class SshProbeResult(
    val jumpHost: String,
    val jumpPort: Int,
    val algorithm: String,
    val fingerprintSha256: String,
)

data class WolDispatchResult(
    val macAddress: String,
    val broadcastTargets: List<String>,
)

enum class BackupRestoreMode {
    MERGE,
    REPLACE,
}

data class BackupImportData(
    val createdAt: String,
    val appVersion: String,
    val hostsCount: Int,
    val hostsWithSecrets: Int,
    val playbooksCount: Int,
    val includesHostSecrets: Boolean,
    val skippedSandboxHosts: Int,
    val targets: List<SavedTarget>,
    val keyDeck: List<CustomShortcutButton>,
    val uiLanguage: String? = null,
) {
    override fun toString(): String =
        "BackupImportData(createdAt=$createdAt, appVersion=$appVersion, hostsCount=$hostsCount, " +
            "hostsWithSecrets=$hostsWithSecrets, skippedSandboxHosts=$skippedSandboxHosts)"
}

/**
 * Checks whether [host] is an IPv4 address in the Tailscale CGNAT range (`100.64.0.0/10`,
 * i.e. `100.64.0.0` – `100.127.255.255`).
 */
fun isTailscaleCgnatIp(host: String): Boolean {
    val parts = host.trim().split('.')
    if (parts.size != 4) return false
    val octets = parts.map { it.toIntOrNull() ?: return false }
    if (octets.any { it !in 0..255 }) return false
    return octets[0] == 100 && octets[1] in 64..127
}

fun groupTargetsByTag(targets: List<SavedTarget>): List<Pair<String, List<SavedTarget>>> {
    val grouped = linkedMapOf<String, MutableList<SavedTarget>>()
    val untagged = mutableListOf<SavedTarget>()
    for (target in targets) {
        val primaryTag = target.tags.firstOrNull { it.isNotBlank() }?.trim()
        if (primaryTag == null) {
            untagged += target
        } else {
            grouped.getOrPut(primaryTag) { mutableListOf() } += target
        }
    }
    val sorted = grouped.entries
        .sortedBy { it.key.lowercase() }
        .map { it.key to it.value.toList() }
        .toMutableList()
    if (untagged.isNotEmpty()) {
        sorted += "Untagged" to untagged.toList()
    }
    return sorted
}

fun distinctSortedTags(targets: List<SavedTarget>): List<Pair<String, Int>> {
    val counts = linkedMapOf<String, Int>()
    for (t in targets) {
        t.tags.map { it.trim() }.filter { it.isNotEmpty() }.distinct().forEach { tag ->
            counts[tag] = (counts[tag] ?: 0) + 1
        }
    }
    return counts.entries
        .sortedBy { it.key.lowercase() }
        .map { it.key to it.value }
}
