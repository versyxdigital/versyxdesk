package digital.versyx.versyxdesk.ui.scanner

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.Camera
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.FlashOff
import androidx.compose.material.icons.outlined.FlashOn
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Open-source CameraX + ZXing Core (Apache-2.0, zero Google Play Services / ML Kit) QR Code
 * scanner for `versyxdesk://pair?...` and `versyxdesk://companion?...` codes with manual URI paste
 * fallback. Unbinds CameraX strictly before shutting down the analyzer executor on exit.
 */
@Composable
fun QrScannerScreen(
    onScannedUri: (String) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    var hasCameraPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasCameraPermission = granted
    }

    LaunchedEffect(Unit) {
        if (!hasCameraPermission) {
            permissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    var torchEnabled by remember { mutableStateOf(false) }
    var boundCamera by remember { mutableStateOf<Camera?>(null) }
    var boundCameraProvider by remember { mutableStateOf<ProcessCameraProvider?>(null) }
    var manualUri by remember { mutableStateOf("") }
    val scanDispatched = remember { AtomicBoolean(false) }
    val disposed = remember { AtomicBoolean(false) }
    val analysisExecutor = remember { Executors.newSingleThreadExecutor() }

    DisposableEffect(Unit) {
        onDispose {
            disposed.set(true)
            runCatching { boundCameraProvider?.unbindAll() }
            boundCameraProvider = null
            boundCamera = null
            analysisExecutor.shutdownNow()
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage),
    ) {
        if (hasCameraPermission) {
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { ctx ->
                    val previewView = PreviewView(ctx).apply {
                        scaleType = PreviewView.ScaleType.FILL_CENTER
                    }
                    val providerFuture = ProcessCameraProvider.getInstance(ctx)
                    providerFuture.addListener(
                        {
                            if (disposed.get()) return@addListener
                            val cameraProvider = runCatching { providerFuture.get() }.getOrNull() ?: return@addListener
                            if (disposed.get()) {
                                runCatching { cameraProvider.unbindAll() }
                                return@addListener
                            }
                            boundCameraProvider = cameraProvider
                            val preview = Preview.Builder().build().also {
                                it.surfaceProvider = previewView.surfaceProvider
                            }
                            val analysis = ImageAnalysis.Builder()
                                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                                .build()
                                .also { imgAnalysis ->
                                    imgAnalysis.setAnalyzer(
                                        analysisExecutor,
                                        ZxingQrAnalyzer { payload ->
                                            if (!disposed.get() &&
                                                payload.startsWith("versyxdesk://", ignoreCase = true) &&
                                                scanDispatched.compareAndSet(false, true)
                                            ) {
                                                ContextCompat.getMainExecutor(ctx).execute {
                                                    if (!disposed.get()) {
                                                        onScannedUri(payload)
                                                    }
                                                }
                                            }
                                        },
                                    )
                                }
                            runCatching {
                                cameraProvider.unbindAll()
                                boundCamera = cameraProvider.bindToLifecycle(
                                    lifecycleOwner,
                                    CameraSelector.DEFAULT_BACK_CAMERA,
                                    preview,
                                    analysis,
                                )
                            }
                        },
                        ContextCompat.getMainExecutor(ctx),
                    )
                    previewView
                },
            )

            // Crisp monochrome viewfinder reticle overlay
            Canvas(modifier = Modifier.fillMaxSize()) {
                val boxSize = minOf(size.width, size.height) * 0.64f
                val left = (size.width - boxSize) / 2f
                val top = (size.height - boxSize) / 2.3f
                drawRect(
                    color = VersyxColors.TextPrimary,
                    topLeft = Offset(left, top),
                    size = Size(boxSize, boxSize),
                    style = Stroke(width = 3f),
                )
            }
        } else {
            Column(
                modifier = Modifier
                    .align(Alignment.Center)
                    .padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = "Camera permission is required to scan Host QR codes.",
                    style = MaterialTheme.typography.titleMedium,
                    color = VersyxColors.TextPrimary,
                )
                Spacer(modifier = Modifier.height(12.dp))
                OutlinedButton(
                    onClick = { permissionLauncher.launch(Manifest.permission.CAMERA) },
                    shape = RoundedCornerShape(VersyxRadius.Control),
                    border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                ) {
                    Text("Grant Camera Permission", color = VersyxColors.TextPrimary)
                }
            }
        }

        // Top controls
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .padding(16.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Control),
                color = VersyxColors.FloatingSurface,
                border = BorderStroke(1.dp, VersyxColors.Hairline),
            ) {
                IconButton(onClick = onClose) {
                    Icon(Icons.Outlined.Close, contentDescription = "Close scanner", tint = VersyxColors.TextPrimary)
                }
            }
            Text(
                text = "Scan VersyxDesk QR",
                style = MaterialTheme.typography.titleMedium,
                color = VersyxColors.TextPrimary,
                modifier = Modifier
                    .background(VersyxColors.FloatingSurface, RoundedCornerShape(VersyxRadius.Control))
                    .padding(horizontal = 12.dp, vertical = 6.dp),
            )
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Control),
                color = VersyxColors.FloatingSurface,
                border = BorderStroke(1.dp, VersyxColors.Hairline),
            ) {
                IconButton(
                    onClick = {
                        val cam = boundCamera
                        if (cam != null && cam.cameraInfo.hasFlashUnit()) {
                            torchEnabled = !torchEnabled
                            cam.cameraControl.enableTorch(torchEnabled)
                        }
                    },
                ) {
                    Icon(
                        imageVector = if (torchEnabled) Icons.Outlined.FlashOn else Icons.Outlined.FlashOff,
                        contentDescription = "Toggle flashlight",
                        tint = if (torchEnabled) VersyxColors.AccentWarning else VersyxColors.TextPrimary,
                    )
                }
            }
        }

        // Bottom manual pairing URI paste fallback (inset-safe for gesture bar + soft keyboard)
        Surface(
            shape = RoundedCornerShape(topStart = VersyxRadius.Overlay, topEnd = VersyxRadius.Overlay),
            color = VersyxColors.Surface,
            border = BorderStroke(1.dp, VersyxColors.Hairline),
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .imePadding()
                .navigationBarsPadding(),
        ) {
            Column(
                modifier = Modifier.padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = "Point at the Host Card QR code, or paste a pairing link below:",
                    style = MaterialTheme.typography.bodySmall,
                    color = VersyxColors.TextMuted,
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = manualUri,
                        onValueChange = { manualUri = it },
                        singleLine = true,
                        placeholder = { Text("versyxdesk://pair?…", color = VersyxColors.TextDisabled) },
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        colors = OutlinedTextFieldDefaults.colors(
                            focusedBorderColor = VersyxColors.HairlineStrong,
                            unfocusedBorderColor = VersyxColors.Hairline,
                            focusedContainerColor = VersyxColors.Input,
                            unfocusedContainerColor = VersyxColors.Input,
                            focusedTextColor = VersyxColors.TextPrimary,
                            unfocusedTextColor = VersyxColors.TextPrimary,
                        ),
                    )
                    OutlinedButton(
                        onClick = {
                            val trimmed = manualUri.trim()
                            if (trimmed.isNotEmpty()) onScannedUri(trimmed)
                        },
                        enabled = manualUri.isNotBlank(),
                        shape = RoundedCornerShape(VersyxRadius.Control),
                        border = BorderStroke(1.dp, VersyxColors.HairlineStrong),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = VersyxColors.Active,
                            contentColor = VersyxColors.TextPrimary,
                        ),
                    ) {
                        Text("Use")
                    }
                }
            }
        }
    }
}

private class ZxingQrAnalyzer(
    private val onQrDecoded: (String) -> Unit,
) : ImageAnalysis.Analyzer {
    private val reader = QRCodeReader()
    private val hints = mapOf(
        DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
        DecodeHintType.TRY_HARDER to true,
    )

    override fun analyze(imageProxy: ImageProxy) {
        try {
            val plane = imageProxy.planes.firstOrNull() ?: return
            val width = imageProxy.width
            val height = imageProxy.height
            if (width <= 0 || height <= 0) return

            val yBytes = extractContiguousLuma(plane, width, height)
            val source = PlanarYUVLuminanceSource(yBytes, width, height, 0, 0, width, height, false)

            val result = runCatching {
                reader.decode(BinaryBitmap(HybridBinarizer(source)), hints)
            }.getOrNull() ?: runCatching {
                reader.decode(BinaryBitmap(HybridBinarizer(source.invert())), hints)
            }.getOrNull()

            if (result != null && result.text.isNotBlank()) {
                onQrDecoded(result.text)
            }
        } finally {
            reader.reset()
            imageProxy.close()
        }
    }

    private fun extractContiguousLuma(
        plane: ImageProxy.PlaneProxy,
        width: Int,
        height: Int,
    ): ByteArray {
        val buffer = plane.buffer
        buffer.rewind()
        val rowStride = plane.rowStride
        val out = ByteArray(width * height)
        if (rowStride == width) {
            buffer.get(out, 0, out.size)
        } else {
            val row = ByteArray(rowStride)
            for (y in 0 until height) {
                val remaining = buffer.remaining()
                val toRead = minOf(rowStride, remaining)
                if (toRead <= 0) break
                buffer.get(row, 0, toRead)
                System.arraycopy(row, 0, out, y * width, minOf(width, toRead))
            }
        }
        return out
    }
}
