package digital.versyx.versyxdesk.ui.session

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ArrowUpward
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.CreateNewFolder
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.UploadFile
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.FileBrowserEntryInfo
import digital.versyx.versyxdesk.core.FileBrowserResponseInfo
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.files.ActiveTransferItem
import digital.versyx.versyxdesk.files.TransferDirection
import digital.versyx.versyxdesk.files.TransferJobState
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import java.util.Locale

/**
 * Opt-in Owner-only Remote File Browser (`0x3D`/`0x4B`) & Streaming Chunked Transfer (`<= 2 GiB`,
 * SHA-256 verified, resumable) bottom sheet. Supports drive/root browsing, directory navigation,
 * New Folder / Rename / Delete mutations, recursive folder download (`walkRemoteFolder`), Android
 * SAF file upload, Share Sheet pending upload flushing, and per-transfer Cancel buttons.
 */
@Composable
fun FileBrowserSheet(
    browserState: FileBrowserResponseInfo?,
    transfers: List<ActiveTransferItem>,
    fileBrowserAllowed: Boolean,
    filesAllowed: Boolean,
    pendingShareCount: Int,
    onBrowseRoots: () -> Unit,
    onOpenDir: (String) -> Unit,
    onCreateDir: (parentPath: String, name: String) -> Unit,
    onRenameEntry: (fullPath: String, newName: String) -> Unit,
    onDeleteEntry: (fullPath: String) -> Unit,
    onDownloadFile: (filename: String, remoteDir: String?) -> Unit,
    onDownloadFolder: (baseDir: String?, folderName: String) -> Unit,
    onRequestUploadFromDevice: (remoteDir: String?) -> Unit,
    onUploadPendingSharedFiles: (remoteDir: String?) -> Unit,
    onCancelTransfer: (Long) -> Unit,
    onDismiss: () -> Unit,
) {
    var showNewFolderDialog by remember { mutableStateOf(false) }
    var newFolderName by remember { mutableStateOf("") }
    var renamingEntry by remember { mutableStateOf<FileBrowserEntryInfo?>(null) }
    var renameText by remember { mutableStateOf("") }
    var deletingEntry by remember { mutableStateOf<FileBrowserEntryInfo?>(null) }

    val currentPath = browserState?.currentPath

    if (showNewFolderDialog && currentPath != null) {
        AlertDialog(
            onDismissRequest = { showNewFolderDialog = false },
            containerColor = VersyxColors.Surface,
            title = { Text("New Folder", color = VersyxColors.TextPrimary) },
            text = {
                OutlinedTextField(
                    value = newFolderName,
                    onValueChange = { newFolderName = it },
                    label = { Text("Folder name") },
                    singleLine = true,
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val trimmed = newFolderName.trim()
                        if (trimmed.isNotEmpty()) {
                            onCreateDir(currentPath, trimmed)
                        }
                        newFolderName = ""
                        showNewFolderDialog = false
                    },
                ) { Text(L10n.string("common.create", "Create"), color = VersyxColors.AccentLive) }
            },
            dismissButton = {
                TextButton(onClick = { showNewFolderDialog = false }) { Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextSecondary) }
            },
        )
    }

    renamingEntry?.let { entry ->
        AlertDialog(
            onDismissRequest = { renamingEntry = null },
            containerColor = VersyxColors.Surface,
            title = { Text("Rename ${entry.name}", color = VersyxColors.TextPrimary) },
            text = {
                OutlinedTextField(
                    value = renameText,
                    onValueChange = { renameText = it },
                    label = { Text("New name") },
                    singleLine = true,
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val trimmed = renameText.trim()
                        if (trimmed.isNotEmpty() && currentPath != null) {
                            onRenameEntry(joinWindowsPath(currentPath, entry.name), trimmed)
                        }
                        renamingEntry = null
                    },
                ) { Text(L10n.string("common.rename", "Rename"), color = VersyxColors.AccentLive) }
            },
            dismissButton = {
                TextButton(onClick = { renamingEntry = null }) { Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextSecondary) }
            },
        )
    }

    deletingEntry?.let { entry ->
        AlertDialog(
            onDismissRequest = { deletingEntry = null },
            containerColor = VersyxColors.Surface,
            title = { Text("Delete ${entry.name}?", color = VersyxColors.TextPrimary) },
            text = { Text("Permanently remove this item from the remote Windows host?", color = VersyxColors.TextSecondary) },
            confirmButton = {
                TextButton(
                    onClick = {
                        if (currentPath != null) {
                            onDeleteEntry(joinWindowsPath(currentPath, entry.name))
                        }
                        deletingEntry = null
                    },
                ) { Text(L10n.string("common.delete", "Delete"), color = VersyxColors.AccentError) }
            },
            dismissButton = {
                TextButton(onClick = { deletingEntry = null }) { Text(L10n.string("common.cancel", "Cancel"), color = VersyxColors.TextSecondary) }
            },
        )
    }

    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = VersyxColors.Surface,
        contentColor = VersyxColors.TextPrimary,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 12.dp)
                .testTag("file_browser_sheet"),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = L10n.string("mobile.session.files_and_browser", "Files & Browser"),
                    style = MaterialTheme.typography.titleMedium,
                    color = VersyxColors.TextPrimary,
                    modifier = Modifier.weight(1f),
                )
                if (filesAllowed) {
                    OutlinedButton(
                        onClick = { onRequestUploadFromDevice(currentPath) },
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Active,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                        modifier = Modifier.testTag("upload_from_device_btn"),
                    ) {
                        Icon(Icons.Outlined.UploadFile, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text(L10n.string("mobile.session.upload_from_device", "Upload from Device"))
                    }
                }
            }

            if (pendingShareCount > 0 && filesAllowed) {
                Surface(
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    color = VersyxColors.Elevated,
                    border = BorderStroke(1.dp, VersyxColors.AccentLive),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = L10n.stringPlural(
                                "mobile.session.share_queue_ready",
                                pendingShareCount.toLong(),
                                mapOf("count" to pendingShareCount.toString()),
                                "$pendingShareCount shared file(s) ready to upload",
                            ),
                            style = MaterialTheme.typography.bodySmall,
                            color = VersyxColors.TextPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        TextButton(onClick = { onUploadPendingSharedFiles(currentPath) }) {
                            Text("Send", color = VersyxColors.AccentLive)
                        }
                    }
                }
            }

            // Active & recent transfers
            if (transfers.isNotEmpty()) {
                Text("TRANSFERS", style = VersyxMonoStyles.MicroBadge, color = VersyxColors.TextMuted)
                transfers.take(6).forEach { job ->
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = VersyxColors.Card,
                        border = BorderStroke(1.dp, VersyxColors.Hairline),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier.padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    text = "${if (job.direction == TransferDirection.UPLOAD) "UP" else "DN"} · ${job.filename}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = VersyxColors.TextPrimary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                                if (job.state == TransferJobState.STAGING || job.state == TransferJobState.RUNNING) {
                                    IconButton(
                                        onClick = { onCancelTransfer(job.transferId) },
                                        modifier = Modifier.size(24.dp),
                                    ) {
                                        Icon(Icons.Outlined.Close, contentDescription = "Cancel transfer", tint = VersyxColors.AccentError, modifier = Modifier.size(15.dp))
                                    }
                                }
                            }
                            if (job.state == TransferJobState.RUNNING || job.state == TransferJobState.STAGING) {
                                LinearProgressIndicator(
                                    progress = { job.progressFraction },
                                    modifier = Modifier.fillMaxWidth(),
                                    color = VersyxColors.AccentLive,
                                    trackColor = VersyxColors.Hairline,
                                )
                            }
                            val statusText = when (job.state) {
                                TransferJobState.STAGING -> "Staging…"
                                TransferJobState.RUNNING -> "${formatByteSize(job.bytesTransferred)} / ${formatByteSize(job.totalBytes)}"
                                TransferJobState.COMPLETED -> "Verified"
                                TransferJobState.CANCELLED -> "Cancelled"
                                TransferJobState.FAILED -> job.errorDetail ?: "Failed"
                            }
                            Text(
                                text = statusText,
                                style = VersyxMonoStyles.Telemetry,
                                color = when (job.state) {
                                    TransferJobState.COMPLETED -> VersyxColors.AccentLive
                                    TransferJobState.FAILED -> VersyxColors.AccentError
                                    else -> VersyxColors.TextMuted
                                },
                            )
                        }
                    }
                }
                HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
            }

            if (!fileBrowserAllowed) {
                Text(
                    text = "Remote file browsing isn't available for this connection. Enable it in VersyxDesk Host settings using an Owner access token.",
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
            } else {
                // Drive roots strip
                val roots = browserState?.roots.orEmpty()
                if (roots.isNotEmpty()) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        roots.forEach { root ->
                            Surface(
                                shape = RoundedCornerShape(VersyxRadius.Control),
                                color = VersyxColors.Card,
                                border = BorderStroke(1.dp, VersyxColors.Hairline),
                                modifier = Modifier.clickable { onOpenDir(root.path) },
                            ) {
                                Text(
                                    text = root.label,
                                    style = VersyxMonoStyles.MicroBadge,
                                    color = VersyxColors.TextPrimary,
                                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                )
                            }
                        }
                    }
                }

                // Current path bar + up + new folder
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    IconButton(
                        onClick = {
                            val parent = browserState?.parentPath
                            if (!parent.isNullOrBlank()) onOpenDir(parent) else onBrowseRoots()
                        },
                        modifier = Modifier.size(30.dp),
                    ) {
                        Icon(Icons.Outlined.ArrowUpward, contentDescription = "Up", tint = VersyxColors.TextSecondary, modifier = Modifier.size(16.dp))
                    }
                    Text(
                        text = currentPath ?: "Roots",
                        style = VersyxMonoStyles.Endpoint,
                        color = VersyxColors.TextSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (currentPath != null) {
                        IconButton(
                            onClick = { showNewFolderDialog = true },
                            modifier = Modifier.size(30.dp),
                        ) {
                            Icon(Icons.Outlined.CreateNewFolder, contentDescription = "New Folder", tint = VersyxColors.TextPrimary, modifier = Modifier.size(18.dp))
                        }
                    }
                }

                browserState?.error?.let { err ->
                    Text(text = err, style = MaterialTheme.typography.bodySmall, color = VersyxColors.AccentError)
                }

                val entries = browserState?.entries.orEmpty()
                entries.forEach { entry ->
                    Surface(
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        color = VersyxColors.Card,
                        border = BorderStroke(1.dp, VersyxColors.Hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                if (entry.isDir && currentPath != null) {
                                    onOpenDir(joinWindowsPath(currentPath, entry.name))
                                } else {
                                    onDownloadFile(entry.name, currentPath)
                                }
                            },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = if (entry.isDir) Icons.Outlined.Folder else Icons.Outlined.Description,
                                contentDescription = null,
                                tint = if (entry.isDir) VersyxColors.TextPrimary else VersyxColors.TextMuted,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(8.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = entry.name,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = VersyxColors.TextPrimary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                if (!entry.isDir) {
                                    Text(
                                        text = formatByteSize(entry.size),
                                        style = VersyxMonoStyles.Telemetry,
                                        color = VersyxColors.TextMuted,
                                    )
                                }
                            }
                            IconButton(
                                onClick = {
                                    if (entry.isDir) {
                                        onDownloadFolder(currentPath, entry.name)
                                    } else {
                                        onDownloadFile(entry.name, currentPath)
                                    }
                                },
                                modifier = Modifier.size(28.dp),
                            ) {
                                Icon(Icons.Outlined.Download, contentDescription = "Download", tint = VersyxColors.TextPrimary, modifier = Modifier.size(16.dp))
                            }
                            if (!entry.readonly && currentPath != null) {
                                IconButton(
                                    onClick = {
                                        renameText = entry.name
                                        renamingEntry = entry
                                    },
                                    modifier = Modifier.size(28.dp),
                                ) {
                                    Icon(Icons.Outlined.Edit, contentDescription = "Rename", tint = VersyxColors.TextMuted, modifier = Modifier.size(15.dp))
                                }
                                IconButton(
                                    onClick = { deletingEntry = entry },
                                    modifier = Modifier.size(28.dp),
                                ) {
                                    Icon(Icons.Outlined.Delete, contentDescription = "Delete", tint = VersyxColors.TextMuted, modifier = Modifier.size(15.dp))
                                }
                            }
                        }
                    }
                }
            }
            Spacer(modifier = Modifier.height(12.dp))
        }
    }
}

internal fun joinWindowsPath(dir: String, child: String): String {
    val trimmed = dir.trimEnd('\\', '/')
    return if (trimmed.isEmpty()) child else "$trimmed\\$child"
}

internal fun formatByteSize(bytes: Long): String {
    val safe = bytes.coerceAtLeast(0L)
    return when {
        safe >= 1_073_741_824L -> String.format(Locale.US, "%.2f GiB", safe / 1_073_741_824.0)
        safe >= 1_048_576L -> String.format(Locale.US, "%.1f MiB", safe / 1_048_576.0)
        safe >= 1024L -> String.format(Locale.US, "%.1f KiB", safe / 1024.0)
        else -> "$safe B"
    }
}
