package digital.versyx.versyxdesk.files

import digital.versyx.versyxdesk.FakeDesktopSessionHandle
import digital.versyx.versyxdesk.core.FileBrowserResponseInfo
import digital.versyx.versyxdesk.core.WalkFileEntryInfo
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

@OptIn(ExperimentalCoroutinesApi::class)
class FileTransferManagerTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun chunkedUploadDownloadCancelAndPaginatedFolderWalkWorkEndToEnd() = runTest {
        val handle = FakeDesktopSessionHandle()
        handle.walkPages = mapOf(
            0 to FileBrowserResponseInfo(
                ok = true,
                allowed = true,
                roots = emptyList(),
                currentPath = "C:\\Work",
                parentPath = "C:\\",
                entries = emptyList(),
                walkFiles = listOf(WalkFileEntryInfo("a.txt", 10L, 0L)),
                nextCursor = 1,
                truncated = true,
            ),
            1 to FileBrowserResponseInfo(
                ok = true,
                allowed = true,
                roots = emptyList(),
                currentPath = "C:\\Work",
                parentPath = "C:\\",
                entries = emptyList(),
                walkFiles = listOf(
                    WalkFileEntryInfo("nested/b.txt", 20L, 0L),
                    WalkFileEntryInfo("other/b.txt", 25L, 0L),
                ),
                nextCursor = null,
                truncated = false,
            ),
        )

        val root = tempFolder.newFolder("transfers")
        val manager = FileTransferManager(root, sessionProvider = { handle }, scope = this)

        // Upload local file
        val srcFile = tempFolder.newFile("demo-upload.bin").apply { writeBytes(ByteArray(128) { 7 }) }
        val upId = manager.enqueueLocalFileUpload(srcFile, remoteDir = "C:\\Work")
        assertNotNull(upId)
        advanceUntilIdle()
        assertEquals(1, handle.uploadedFiles.size)
        assertEquals(TransferJobState.COMPLETED, manager.transfers.value.first { it.transferId == upId }.state)

        // Download single file & verify SHA-256 metadata populated
        val dnId = manager.enqueueDownload("notes.md", remoteDir = "C:\\Work")
        assertNotNull(dnId)
        advanceUntilIdle()
        val dnItem = manager.transfers.value.first { it.transferId == dnId }
        assertEquals(TransferJobState.COMPLETED, dnItem.state)
        assertEquals("0123456789abcdef", dnItem.sha256Hex)

        // Cancel transfer propagates transferId to session handle
        manager.cancelTransfer(upId!!)
        assertTrue(handle.cancelledTransfers.contains(upId))

        // Paginated recursive folder walk preserves POSIX subdirectories in Windows effectiveDir and local storage
        val walked = manager.enqueueFolderDownload("C:\\Work", "Docs").getOrThrow()
        advanceUntilIdle()
        assertEquals(3, walked)
        assertTrue(handle.downloadedFiles.any { it.first == "a.txt" && it.second == "C:\\Work\\Docs" })
        assertTrue(handle.downloadedFiles.any { it.first == "b.txt" && it.second == "C:\\Work\\Docs\\nested" })
        assertTrue(handle.downloadedFiles.any { it.first == "b.txt" && it.second == "C:\\Work\\Docs\\other" })
        // Distinct subfolders must NOT clobber same-named files locally
        val savedPaths = manager.transfers.value.filter { it.filename == "b.txt" }.mapNotNull { it.savedPath }.toSet()
        assertEquals(2, savedPaths.size)

        // Filename sanitization blocks path traversal and control characters
        assertEquals("secret.txt", FileTransferManager.sanitizeFilename("../../etc/secret.txt"))
        assertEquals("bad_name.bin", FileTransferManager.sanitizeFilename("bad:name.bin"))

        // External share URI validation blocks file:// and own FileProvider/package authorities
        val pkg = "digital.versyx.versyxdesk"
        assertTrue(
            FileTransferManager.validateExternalContentUriParts("content", "com.android.providers.media.documents", pkg),
        )
        assertEquals(
            false,
            FileTransferManager.validateExternalContentUriParts("file", "", pkg),
        )
        assertEquals(
            false,
            FileTransferManager.validateExternalContentUriParts("content", "$pkg.fileprovider", pkg),
        )
        assertEquals(
            false,
            FileTransferManager.validateExternalContentUriParts("content", pkg, pkg),
        )
        assertEquals(
            false,
            FileTransferManager.validateExternalContentUriParts("content", "0@$pkg.fileprovider", pkg),
        )
        assertEquals(
            false,
            FileTransferManager.validateExternalContentUriParts("content", "10@$pkg", pkg),
        )
        assertEquals(
            false,
            FileTransferManager.validateExternalContentUriParts("content", "$pkg.fileprovider:443", pkg),
        )
    }
}
