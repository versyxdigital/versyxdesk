package digital.versyx.versyxdesk.core

import digital.versyx.versyxdesk.FakeMobileCoreBridge
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlViewModel
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SavedTargetModelsTest {

    @Test
    fun secretFieldsAreRedactedInToString() {
        val ssh = SavedSshTunnel(
            enabled = true,
            jumpHost = "198.51.100.20",
            jumpPort = 22,
            username = "ops",
            privateKeyPem = "-----BEGIN OPENSSH PRIVATE KEY-----DEMO-----END OPENSSH PRIVATE KEY-----",
            keyPassphrase = "demo-key-passphrase",
            password = "demo-ssh-password",
        )
        val target = SavedTarget(
            name = "Studio PC",
            protocol = TargetProtocol.NATIVE,
            hostname = "192.0.2.10",
            port = 4685,
            password = "VXD-DEMO-TOKEN-0001",
            sshTunnel = ssh,
        )

        val dumped = target.toString()
        assertFalse(dumped.contains("VXD-DEMO-TOKEN-0001"))
        assertFalse(dumped.contains("OPENSSH PRIVATE KEY"))
        assertFalse(dumped.contains("demo-key-passphrase"))
        assertFalse(dumped.contains("demo-ssh-password"))
        assertTrue(dumped.contains("[REDACTED]"))
    }

    @Test
    fun jsonRoundTripPreservesTargetAndTags() {
        val original = SavedTarget(
            id = "host-1",
            name = "Render Node",
            protocol = TargetProtocol.RDP,
            hostname = "203.0.113.44",
            port = 3389,
            username = "artist",
            password = "VXD-DEMO-RDP-PASS",
            rdpSecurity = RdpSecurityMode.NLA,
            tags = listOf("studio", "gpu"),
            macAddress = "AA:BB:CC:DD:EE:FF",
        )
        val encoded = Json.encodeToString(SavedTarget.serializer(), original)
        val decoded = Json.decodeFromString(SavedTarget.serializer(), encoded)
        assertEquals(original, decoded)
        assertTrue(decoded.hasSecrets())
    }

    @Test
    fun tailscaleCgnatClassifierIdentifiesRangeAccurately() {
        assertTrue(isTailscaleCgnatIp("100.64.0.1"))
        assertTrue(isTailscaleCgnatIp("100.127.255.254"))
        assertFalse(isTailscaleCgnatIp("100.63.255.255"))
        assertFalse(isTailscaleCgnatIp("100.128.0.1"))
        assertFalse(isTailscaleCgnatIp("192.0.2.10"))
        assertFalse(isTailscaleCgnatIp("workstation.example.net"))
    }

    @Test
    fun tagFilteringAndGroupingPutUntaggedLast() {
        val t1 = SavedTarget(id = "1", name = "Alpha", hostname = "192.0.2.1", tags = listOf("work"))
        val t2 = SavedTarget(id = "2", name = "Beta", hostname = "192.0.2.2", tags = listOf("gaming", "work"))
        val t3 = SavedTarget(id = "3", name = "Gamma", hostname = "192.0.2.3", tags = emptyList())
        val all = listOf(t1, t2, t3)

        val tags = distinctSortedTags(all)
        assertEquals(listOf("gaming" to 1, "work" to 2), tags)

        val groups = groupTargetsByTag(all)
        assertEquals(listOf("gaming", "work", "Untagged"), groups.map { it.first })
        assertEquals(listOf(t2), MissionControlViewModel.filterTargets(all, "#gam", null))
        assertEquals(listOf(t1, t2), MissionControlViewModel.filterTargets(all, "", "work"))
    }

    @Test
    fun pairingUriPrefillAndExpiredTokenDetection() {
        val bridge = FakeMobileCoreBridge()
        val fp = "a".repeat(64)
        val raw = "versyxdesk://pair?host=192.0.2.55&port=4685&name=LabPC&token=VXD-DEMO-PAIR&fp=$fp&role=guest&exp=1700000000"
        val parsed = bridge.parseVersyxUri(raw) as ParsedVersyxUri.Host
        val target = MissionControlViewModel.targetFromPairing(parsed.pairing)

        assertEquals("LabPC", target.name)
        assertEquals("192.0.2.55", target.hostname)
        assertEquals(4685, target.port)
        assertEquals(fp, target.pinnedCertSha256)
        assertEquals(TokenRoleKind.SUPPORT_GUEST, target.advisoryRole)
        assertTrue(parsed.pairing.isExpired(nowEpochSec = 1_750_000_000L))
        assertFalse(parsed.pairing.isExpired(nowEpochSec = 1_600_000_000L))
    }
}
