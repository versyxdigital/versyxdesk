package digital.versyx.versyxdesk.ui.vault

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Fingerprint
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import digital.versyx.versyxdesk.vault.VaultLockState

@Composable
fun VaultLockScreen(
    lockState: VaultLockState,
    errorMessage: String?,
    onUnlockClick: () -> Unit,
    onResetInvalidatedVault: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage)
            .pointerInput(Unit) {
                // Consume all touches so nothing behind the Vault Lock overlay can be interacted with.
                awaitPointerEventScope {
                    while (true) {
                        awaitPointerEvent().changes.forEach { it.consume() }
                    }
                }
            }
            .padding(24.dp)
            .testTag("vault_lock_screen"),
        contentAlignment = Alignment.Center,
    ) {
        if (lockState is VaultLockState.Initializing) {
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                CircularProgressIndicator(
                    modifier = Modifier.size(28.dp),
                    strokeWidth = 2.dp,
                    color = VersyxColors.TextPrimary,
                )
                Text(
                    text = "Securing Vault…",
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
            }
            return@Box
        }

        Surface(
            shape = RoundedCornerShape(VersyxRadius.Card),
            color = VersyxColors.Surface,
            border = BorderStroke(1.dp, VersyxColors.Hairline),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier.padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val invalidated = lockState is VaultLockState.KeyInvalidated
                Icon(
                    imageVector = if (invalidated) Icons.Outlined.WarningAmber else Icons.Outlined.Lock,
                    contentDescription = null,
                    tint = if (invalidated) VersyxColors.AccentError else VersyxColors.TextPrimary,
                    modifier = Modifier.size(40.dp),
                )
                Text(
                    text = if (invalidated) {
                        L10n.string("mobile.vault.biometric_invalidated_recovery", "Hardware Key Invalidated")
                    } else {
                        L10n.string("mobile.vault.locked_title", "Security Vault Locked")
                    },
                    style = MaterialTheme.typography.headlineSmall,
                    color = VersyxColors.TextPrimary,
                )
                val subtitle = when (lockState) {
                    is VaultLockState.KeyInvalidated -> lockState.message
                    is VaultLockState.Locked -> lockState.reason
                        ?: "Authenticate with biometrics or your device PIN to decrypt saved PCs."
                    VaultLockState.Initializing,
                    VaultLockState.Unlocked -> ""
                }
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                    textAlign = TextAlign.Center,
                )

                if (!errorMessage.isNullOrBlank()) {
                    Text(
                        text = errorMessage,
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.AccentError,
                        textAlign = TextAlign.Center,
                    )
                }

                Spacer(modifier = Modifier.height(4.dp))

                if (invalidated) {
                    OutlinedButton(
                        onClick = onResetInvalidatedVault,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.AccentError),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Elevated,
                            contentColor = VersyxColors.AccentError,
                        ),
                    ) {
                        Text("Reset Vault & Re-Import .vxdbackup")
                    }
                } else {
                    OutlinedButton(
                        onClick = onUnlockClick,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("vault_unlock_btn"),
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.TextPrimary),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Active,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                    ) {
                        Icon(Icons.Outlined.Fingerprint, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(L10n.string("mobile.vault.unlock_with_biometrics", "Unlock with Biometrics"))
                    }
                }
            }
        }
    }
}
