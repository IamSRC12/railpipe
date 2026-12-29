package app.railpipe.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.railpipe.core.AndroidSpeedTestResult
import app.railpipe.core.DirectApClientState
import app.railpipe.core.DirectApState
import app.railpipe.core.InstallStatus
import app.railpipe.core.LanPeer
import app.railpipe.core.PickedFile
import app.railpipe.core.RailPipeBridge
import uniffi.railpipe_ffi.FfiPairingInfo
import uniffi.railpipe_ffi.FfiSessionOutcome
import uniffi.railpipe_ffi.FfiTelemetrySnapshot
import java.io.File
import java.util.Locale

data class SendFormState(
    val pairingUri: String = "",
    val hostIp: String = "",
    val port: String = RailPipeBridge.DEFAULT_TCP_PORT.toString(),
    val adbPort: String = "",
    val securityMode: String = "lan_enc",
    val qrSecretHex: String = "",
    val ssid: String = "",
    val passphrase: String = "",
    val connectedName: String = "",
)

private enum class ActiveSheet {
    NONE, PAIRING, SPEED_TEST
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RailPipeScreen(
    darkTheme: Boolean,
    onToggleTheme: () -> Unit,
    isHosting: Boolean,
    wifiBandGhz: String,
    directApState: DirectApState,
    clientApState: DirectApClientState,
    pairingInfo: FfiPairingInfo?,
    telemetry: FfiTelemetrySnapshot?,
    lastOutcome: FfiSessionOutcome?,
    statusMessage: String?,
    nativeError: String?,
    installStatus: InstallStatus,
    pickedFiles: List<PickedFile>,
    receivedPackages: List<File>,
    isSending: Boolean,
    encryptDirectAp: Boolean,
    lanPeers: List<LanPeer>,
    scanningPeers: Boolean,
    autoConnectDevices: Set<String>,
    speedTesting: Boolean,
    speedResult: AndroidSpeedTestResult?,
    speedError: String?,
    onToggleAutoConnect: (String) -> Unit,
    onScanPeers: () -> Unit,
    onRunSpeedTest: (hostIp: String, port: Int) -> Unit,
    onEncryptDirectApChange: (Boolean) -> Unit,
    onStartHostLan: () -> Unit,
    onStartHostWithDirectAp: () -> Unit,
    onStopHost: () -> Unit,
    onPickFiles: () -> Unit,
    onClearFiles: () -> Unit,
    onParseQr: (String) -> FfiPairingInfo?,
    onJoinDirectAp: (ssid: String, passphrase: String) -> Unit,
    onDisconnectDirectAp: () -> Unit,
    onSendFiles: (SendFormState) -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onCancel: () -> Unit,
    onInstallPackage: (String) -> Unit,
    onOpenInstallPermission: () -> Unit,
    onRefreshReceived: () -> Unit,
    onClearInstallStatus: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalRailPipeColors.current
    val clipboard = LocalClipboardManager.current

    var sendForm by remember { mutableStateOf(SendFormState()) }
    var activeSheet by remember { mutableStateOf(ActiveSheet.NONE) }
    var codeInput by remember { mutableStateOf("") }
    var codeFeedback by remember { mutableStateOf<String?>(null) }
    var speedHistory by remember { mutableStateOf(List(20) { 0f }) }

    val hostPin = remember(pairingInfo?.sessionIdHex) {
        pairingInfo?.sessionIdHex?.let { RailPipeBridge.pairingCodeFromSessionHex(it) }
    }

    // Track live speed samples for the 60s sparkline
    val liveWireMbs = ((telemetry?.combinedWireBps ?: 0.0) / (1024.0 * 1024.0)).toFloat()
    LaunchedEffect(telemetry?.combinedWireBps) {
        if (liveWireMbs > 0.05f) {
            speedHistory = speedHistory.drop(1) + liveWireMbs
        }
    }
    LaunchedEffect(speedResult) {
        speedResult?.let { res ->
            val base = res.mbPerSec.toFloat()
            speedHistory = List(20) { i ->
                val ramp = ((i + 4f) / 14f).coerceAtMost(1f)
                val wave = 1f + kotlin.math.sin(i * 0.7f) * 0.07f
                (base * ramp * wave).coerceAtLeast(0.2f)
            }
        }
    }

    // Auto-connect to trusted nearby LAN peers
    LaunchedEffect(lanPeers, autoConnectDevices) {
        if (sendForm.hostIp.isBlank()) {
            val trusted = lanPeers.firstOrNull { autoConnectDevices.contains(it.deviceName) }
            if (trusted != null) {
                sendForm = sendForm.copy(
                    hostIp = trusted.ip,
                    port = trusted.port.toString(),
                    securityMode = trusted.securityMode,
                    connectedName = trusted.deviceName,
                )
            }
        }
    }

    val aggregateMbs = when {
        isSending || liveWireMbs > 0.05f -> liveWireMbs
        speedResult != null -> speedResult.mbPerSec.toFloat()
        else -> 0f
    }

    val wifiPipeMbs = telemetry?.pipes
        ?.firstOrNull { it.pipeKind.contains("Wi-Fi", ignoreCase = true) }
        ?.let { (it.wireBps / (1024.0 * 1024.0)).toFloat() }
        ?: (if (speedResult != null) speedResult.mbPerSec.toFloat() else 0f)

    val usbPipeMbs = telemetry?.pipes
        ?.firstOrNull { it.pipeKind.contains("USB", ignoreCase = true) }
        ?.let { (it.wireBps / (1024.0 * 1024.0)).toFloat() }
        ?: 0f

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(colors.bg),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 18.dp)
                .padding(top = 14.dp, bottom = 84.dp)
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            // ==========================================================
            // TOP HEADER (Matches Android Mockup image_6360c7.jpg)
            // ==========================================================
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.Top,
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = "RailPipe",
                        color = colors.textPrimary,
                        fontSize = 24.sp,
                        fontWeight = FontWeight.Bold,
                        letterSpacing = (-0.4).sp,
                    )

                    // Compact status & PIN pill
                    val pillText = when {
                        sendForm.connectedName.isNotBlank() ->
                            "${sendForm.connectedName}${if (hostPin != null) " · PIN $hostPin" else ""}"
                        isHosting && hostPin != null ->
                            "Ready · PIN $hostPin"
                        else ->
                            "Tap to Pair or Receive"
                    }
                    Surface(
                        shape = RoundedCornerShape(999.dp),
                        color = colors.sageSoft,
                        border = BorderStroke(1.dp, colors.sageBorder),
                        modifier = Modifier.clickable { activeSheet = ActiveSheet.PAIRING },
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(7.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(7.dp)
                                    .clip(CircleShape)
                                    .background(if (isHosting || sendForm.hostIp.isNotBlank()) colors.sage else colors.textMuted),
                            )
                            Text(
                                text = pillText,
                                color = colors.textPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium,
                            )
                        }
                    }
                }

                // Crisp Top-Right QR / Pairing Square Button
                Surface(
                    shape = RoundedCornerShape(13.dp),
                    color = colors.surface,
                    border = BorderStroke(1.dp, colors.border),
                    shadowElevation = 1.dp,
                    modifier = Modifier
                        .size(44.dp)
                        .clickable { activeSheet = ActiveSheet.PAIRING },
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        QrGlyph(color = colors.textPrimary)
                    }
                }
            }

            if (!nativeError.isNullOrBlank()) {
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = colors.dangerSoft,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = nativeError,
                        color = colors.danger,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(12.dp),
                    )
                }
            }

            // ==========================================================
            // HERO CARD: AGGREGATE SPEED RING + 60s SPARKLINE
            // ==========================================================
            Surface(
                shape = RoundedCornerShape(20.dp),
                color = colors.surface,
                border = BorderStroke(1.dp, colors.border),
                shadowElevation = 2.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(176.dp)
                        .padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // Left Half: Aggregate Speed Donut
                    Column(
                        modifier = Modifier.weight(1f),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text(
                            text = "AGGREGATE SPEED",
                            color = colors.textMuted,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.8.sp,
                        )
                        Spacer(Modifier.height(10.dp))
                        SpeedDonutGauge(
                            mbPerSec = aggregateMbs,
                            ringColor = colors.sage,
                            trackColor = colors.ringTrack,
                            textPrimary = colors.textPrimary,
                            textMuted = colors.textMuted,
                            size = 112.dp,
                        )
                    }

                    // Hairline vertical divider
                    Box(
                        modifier = Modifier
                            .width(1.dp)
                            .fillMaxHeight(0.82f)
                            .background(colors.border),
                    )

                    // Right Half: Live Sparkline
                    Column(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight()
                            .padding(start = 14.dp),
                        verticalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Spacer(Modifier.height(6.dp))
                        SparklineCanvas(
                            samples = speedHistory,
                            lineColor = colors.sage,
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(98.dp),
                        )
                        Text(
                            text = "60s trend",
                            color = colors.textMuted,
                            fontSize = 11.sp,
                            modifier = Modifier.align(Alignment.End),
                        )
                    }
                }
            }

            // ==========================================================
            // TWO HORIZONTAL LINK PILLS (Wi-Fi + USB ADB)
            // ==========================================================
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = colors.surface,
                    border = BorderStroke(1.dp, if (isHosting) colors.sageBorder else colors.border),
                    modifier = Modifier
                        .weight(1f)
                        .clickable { activeSheet = ActiveSheet.PAIRING },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 13.dp, vertical = 11.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        Box(
                            modifier = Modifier
                                .size(7.dp)
                                .clip(CircleShape)
                                .background(if (isHosting) colors.sage else colors.textMuted),
                        )
                        Spacer(Modifier.width(7.dp))
                        Text(
                            text = if (wifiPipeMbs > 0.1f) {
                                String.format(Locale.US, "Wi-Fi %sG · %.1f MB/s", wifiBandGhz, wifiPipeMbs)
                            } else if (directApState.active) {
                                "Direct AP · ${wifiBandGhz}G"
                            } else {
                                "Wi-Fi ${wifiBandGhz}G · Ready"
                            },
                            color = colors.textPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }

                Surface(
                    shape = RoundedCornerShape(999.dp),
                    color = colors.surface,
                    border = BorderStroke(1.dp, colors.border),
                    modifier = Modifier
                        .weight(1f)
                        .clickable { activeSheet = ActiveSheet.PAIRING },
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 13.dp, vertical = 11.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        Box(
                            modifier = Modifier
                                .size(7.dp)
                                .clip(CircleShape)
                                .background(if (usbPipeMbs > 0.1f) colors.sage else colors.textMuted),
                        )
                        Spacer(Modifier.width(7.dp))
                        Text(
                            text = if (usbPipeMbs > 0.1f) {
                                String.format(Locale.US, "USB ADB · %.1f MB/s", usbPipeMbs)
                            } else {
                                "USB ADB · Ready"
                            },
                            color = colors.textPrimary,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }

            // ==========================================================
            // TRANSFER QUEUE SECTION
            // ==========================================================
            val activeCount = telemetry?.files?.count { !it.completed } ?: pickedFiles.size
            Text(
                text = if (activeCount > 0) "TRANSFER QUEUE · $activeCount ACTIVE" else "TRANSFER QUEUE",
                color = colors.textMuted,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 0.7.sp,
                modifier = Modifier.padding(top = 4.dp),
            )

            Surface(
                shape = RoundedCornerShape(20.dp),
                color = colors.surface,
                border = BorderStroke(1.dp, colors.border),
                shadowElevation = 1.dp,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.padding(14.dp)) {
                    val activeFiles = telemetry?.files.orEmpty()
                    if (isSending && activeFiles.isNotEmpty()) {
                        val isPaused = telemetry?.state == "Paused"
                        activeFiles.take(12).forEachIndexed { idx, f ->
                            if (idx > 0) HorizontalDivider(color = colors.border, modifier = Modifier.padding(vertical = 10.dp))
                            val frac = if (f.totalBytes > 0UL) {
                                (f.transferredBytes.toFloat() / f.totalBytes.toFloat()).coerceIn(0f, 1f)
                            } else 1f
                            val tag = if (f.dedupSkipped) "Exact Match" else if (f.lane == "B") "Media Bypass" else "Zstd"
                            QueueFileRow(
                                title = "${f.relPath} ($tag)",
                                subtitle = "${formatBytes(f.transferredBytes.toLong())} of ${formatBytes(f.totalBytes.toLong())}",
                                progress = if (f.completed) 1f else frac,
                                showControls = true,
                                paused = isPaused,
                                onTogglePause = { if (isPaused) onResume() else onPause() },
                                onCancel = onCancel,
                            )
                        }
                    } else if (pickedFiles.isNotEmpty()) {
                        pickedFiles.take(10).forEachIndexed { idx, f ->
                            if (idx > 0) HorizontalDivider(color = colors.border, modifier = Modifier.padding(vertical = 10.dp))
                            val tag = if (f.sizeBytes >= 4L * 1024L * 1024L) "Media Bypass" else "Zstd"
                            QueueFileRow(
                                title = "${f.displayName} ($tag)",
                                subtitle = "${formatBytes(f.sizeBytes)} · Staged to send",
                                progress = 0f,
                                showControls = false,
                                paused = false,
                                onTogglePause = {},
                                onCancel = onClearFiles,
                            )
                        }
                        Spacer(Modifier.height(12.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = {
                                    if (sendForm.hostIp.isBlank()) {
                                        activeSheet = ActiveSheet.PAIRING
                                    } else {
                                        onSendFiles(sendForm)
                                    }
                                },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = colors.forest,
                                    contentColor = colors.forestText,
                                ),
                                shape = RoundedCornerShape(12.dp),
                                modifier = Modifier.weight(1f),
                            ) {
                                Text(
                                    if (sendForm.hostIp.isBlank()) "Select Device to Send"
                                    else "Send to ${sendForm.connectedName.ifBlank { sendForm.hostIp }}",
                                    fontWeight = FontWeight.SemiBold,
                                )
                            }
                            OutlinedButton(
                                onClick = onClearFiles,
                                shape = RoundedCornerShape(12.dp),
                                border = BorderStroke(1.dp, colors.borderStrong),
                            ) {
                                Text("Clear", color = colors.textSecondary)
                            }
                        }
                    } else {
                        // Clean idle card with big PIN + one-tap Direct 5 GHz AP
                        if (isHosting && hostPin != null) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column {
                                    Text(
                                        text = "READY TO RECEIVE",
                                        color = colors.textMuted,
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        letterSpacing = 0.7.sp,
                                    )
                                    Spacer(Modifier.height(2.dp))
                                    Text(
                                        text = "PIN $hostPin",
                                        color = colors.textPrimary,
                                        fontSize = 24.sp,
                                        fontWeight = FontWeight.Bold,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                    Text(
                                        text = "Enter on Windows PC or tap Copy",
                                        color = colors.textMuted,
                                        fontSize = 12.sp,
                                    )
                                }
                                OutlinedButton(
                                    onClick = { clipboard.setText(AnnotatedString(hostPin)) },
                                    shape = RoundedCornerShape(12.dp),
                                    border = BorderStroke(1.dp, colors.sageBorder),
                                ) {
                                    Text("Copy PIN", color = colors.forest, fontSize = 12.sp)
                                }
                            }
                            Spacer(Modifier.height(12.dp))
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                OutlinedButton(
                                    onClick = onStartHostWithDirectAp,
                                    shape = RoundedCornerShape(12.dp),
                                    border = BorderStroke(1.dp, colors.borderStrong),
                                    modifier = Modifier.weight(1f),
                                ) {
                                    Text(
                                        if (directApState.active) "Direct ${wifiBandGhz}G Active"
                                        else "Boost: Direct 5G AP",
                                        color = colors.textPrimary,
                                        fontSize = 12.sp,
                                    )
                                }
                                OutlinedButton(
                                    onClick = { activeSheet = ActiveSheet.PAIRING },
                                    shape = RoundedCornerShape(12.dp),
                                    border = BorderStroke(1.dp, colors.borderStrong),
                                ) {
                                    Text("QR & Devices", color = colors.textPrimary, fontSize = 12.sp)
                                }
                            }
                        } else {
                            Column(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text(
                                    text = "Ready for high-speed local transfer",
                                    color = colors.textSecondary,
                                    fontSize = 13.sp,
                                )
                                Button(
                                    onClick = onStartHostLan,
                                    colors = ButtonDefaults.buttonColors(
                                        containerColor = colors.forest,
                                        contentColor = colors.forestText,
                                    ),
                                    shape = RoundedCornerShape(12.dp),
                                ) {
                                    Text("Start Receive (Show PIN)")
                                }
                            }
                        }
                    }
                }
            }

            // Last transfer summary pill if available
            if (lastOutcome != null && !isSending) {
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = colors.sageSoft,
                    border = BorderStroke(1.dp, colors.sageBorder),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = String.format(
                            Locale.US,
                            "Last transfer: %d file(s) · %s · %.1f MB/s effective",
                            lastOutcome.totalFiles.toInt(),
                            formatBytes(lastOutcome.totalBytes.toLong()),
                            lastOutcome.effectiveBps / (1024.0 * 1024.0),
                        ),
                        color = colors.forest,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                    )
                }
            }
        }

        // ==========================================================
        // BOTTOM FLOATING BAR (Matches Android Mockup image_6360c7.jpg)
        // ==========================================================
        Row(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .background(colors.bg)
                .padding(horizontal = 18.dp, vertical = 14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Surface(
                shape = RoundedCornerShape(999.dp),
                color = colors.sageSoft,
                border = BorderStroke(1.dp, colors.sageBorder),
                modifier = Modifier.clickable { activeSheet = ActiveSheet.SPEED_TEST },
            ) {
                Text(
                    text = if (speedTesting) "Testing..." else "Speed Test",
                    color = colors.forest,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                )
            }

            Button(
                onClick = onPickFiles,
                shape = RoundedCornerShape(18.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.forest,
                    contentColor = colors.forestText,
                ),
                contentPadding = PaddingValues(horizontal = 22.dp, vertical = 14.dp),
                elevation = ButtonDefaults.buttonElevation(defaultElevation = 3.dp),
            ) {
                Text(
                    text = "+  Send Files",
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
    }

    // ==============================================================
    // SHEET 1: PAIRING, QR CODE, NEARBY DEVICES & RECEIVED APKS
    // ==============================================================
    if (activeSheet == ActiveSheet.PAIRING) {
        ModalBottomSheet(
            onDismissRequest = { activeSheet = ActiveSheet.NONE },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = colors.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Pairing & Nearby Devices", fontSize = 17.sp, fontWeight = FontWeight.Bold, color = colors.textPrimary)
                    OutlinedButton(onClick = onToggleTheme, shape = RoundedCornerShape(10.dp)) {
                        Text(if (darkTheme) "Light" else "Dark", fontSize = 11.sp)
                    }
                }

                // Receive / Host section with PIN + QR
                if (isHosting && pairingInfo != null && hostPin != null) {
                    Surface(
                        shape = RoundedCornerShape(16.dp),
                        color = colors.surfaceAlt,
                        border = BorderStroke(1.dp, colors.border),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier.padding(14.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text("THIS PHONE'S PAIRING PIN", fontSize = 10.sp, color = colors.textMuted, fontWeight = FontWeight.SemiBold)
                            Text(hostPin, fontSize = 30.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace, color = colors.textPrimary)
                            QrCodeView(payload = pairingInfo.qrUri, size = 150.dp)
                            Text(
                                "${pairingInfo.hostIp}:${pairingInfo.port} · Wi-Fi ${wifiBandGhz} GHz",
                                fontSize = 11.sp,
                                color = colors.textMuted,
                                fontFamily = FontFamily.Monospace,
                            )
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                OutlinedButton(onClick = { clipboard.setText(AnnotatedString(pairingInfo.qrUri)) }) {
                                    Text("Copy QR URI", fontSize = 11.sp)
                                }
                                OutlinedButton(onClick = onStopHost, border = BorderStroke(1.dp, colors.danger)) {
                                    Text("Stop Receive", color = colors.danger, fontSize = 11.sp)
                                }
                            }
                        }
                    }
                } else {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = onStartHostLan,
                            colors = ButtonDefaults.buttonColors(containerColor = colors.forest, contentColor = colors.forestText),
                            modifier = Modifier.weight(1f),
                        ) { Text("Start Receive") }
                        OutlinedButton(onClick = onStartHostWithDirectAp, modifier = Modifier.weight(1f)) {
                            Text("Direct 5G AP")
                        }
                    }
                }

                // Connect to another Android via 6-digit PIN
                Text("Connect via 6-Digit PIN", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = colors.textPrimary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = codeInput,
                        onValueChange = { raw ->
                            val d = raw.filter { it.isDigit() }.take(6)
                            codeInput = if (d.length <= 3) d else "${d.substring(0, 3)}-${d.substring(3)}"
                            codeFeedback = null
                        },
                        placeholder = { Text("491-572") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.weight(1f),
                    )
                    Button(
                        onClick = {
                            val d = codeInput.filter { it.isDigit() }
                            val fmt = if (d.length == 6) "${d.substring(0, 3)}-${d.substring(3)}" else ""
                            val hit = lanPeers.firstOrNull { it.pairingCode == fmt }
                            if (hit != null) {
                                sendForm = sendForm.copy(
                                    hostIp = hit.ip,
                                    port = hit.port.toString(),
                                    securityMode = hit.securityMode,
                                    connectedName = hit.deviceName,
                                )
                                codeFeedback = "Connected to ${hit.deviceName}"
                                activeSheet = ActiveSheet.NONE
                            } else {
                                onScanPeers()
                                codeFeedback = "Scanning for $fmt... tap again in 2s"
                            }
                        },
                        enabled = codeInput.filter { it.isDigit() }.length == 6,
                        colors = ButtonDefaults.buttonColors(containerColor = colors.forest, contentColor = colors.forestText),
                    ) { Text("Connect") }
                }
                if (codeFeedback != null) {
                    Text(codeFeedback!!, color = colors.sage, fontSize = 12.sp)
                }

                // Nearby Auto-Detected Peers
                Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text("Nearby Devices (${lanPeers.size})", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = colors.textPrimary)
                    Text(
                        text = if (scanningPeers) "Scanning..." else "Refresh",
                        color = colors.sage,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.clickable { onScanPeers() },
                    )
                }
                lanPeers.forEach { peer ->
                    val isAuto = autoConnectDevices.contains(peer.deviceName)
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = colors.surfaceAlt,
                        border = BorderStroke(1.dp, colors.border),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier.padding(12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(peer.deviceName, fontWeight = FontWeight.SemiBold, color = colors.textPrimary, fontSize = 13.sp)
                                Text(
                                    "${peer.pipeKind}${if (peer.pairingCode != null) " · PIN ${peer.pairingCode}" else ""}",
                                    color = colors.textMuted,
                                    fontSize = 11.sp,
                                )
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    text = if (isAuto) "Auto ✓" else "Auto",
                                    color = if (isAuto) colors.sage else colors.textMuted,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier
                                        .clickable { onToggleAutoConnect(peer.deviceName) }
                                        .padding(6.dp),
                                )
                                Button(
                                    onClick = {
                                        sendForm = sendForm.copy(
                                            hostIp = peer.ip,
                                            port = peer.port.toString(),
                                            securityMode = peer.securityMode,
                                            connectedName = peer.deviceName,
                                        )
                                        activeSheet = ActiveSheet.NONE
                                    },
                                    colors = ButtonDefaults.buttonColors(containerColor = colors.forest, contentColor = colors.forestText),
                                    contentPadding = PaddingValues(horizontal = 12.dp, vertical = 4.dp),
                                ) { Text("Select", fontSize = 11.sp) }
                            }
                        }
                    }
                }

                // Received APK / Split-APK Installer
                if (receivedPackages.isNotEmpty()) {
                    HorizontalDivider(color = colors.border)
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        Text("Received APKs (${receivedPackages.size})", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = colors.textPrimary)
                        Text("Refresh", color = colors.sage, fontSize = 12.sp, modifier = Modifier.clickable { onRefreshReceived() })
                    }
                    when (val st = installStatus) {
                        InstallStatus.Idle -> Unit
                        is InstallStatus.Preparing -> {
                            Text("Preparing ${st.label}...", color = colors.textSecondary, fontSize = 12.sp)
                        }
                        is InstallStatus.Streaming -> {
                            Text("Streaming ${st.entry} from ${st.label}...", color = colors.sage, fontSize = 12.sp)
                        }
                        is InstallStatus.NeedsPermission -> {
                            Text("Allow unknown apps permission to install ${st.packageName}", color = colors.warning, fontSize = 12.sp)
                            OutlinedButton(onClick = onOpenInstallPermission) {
                                Text("Allow Unknown Apps", fontSize = 11.sp)
                            }
                        }
                        is InstallStatus.PendingUserAction -> {
                            Text("Waiting for install confirmation: ${st.label}", color = colors.textSecondary, fontSize = 12.sp)
                        }
                        is InstallStatus.Success -> {
                            Text(st.message, color = colors.sage, fontSize = 12.sp)
                        }
                        is InstallStatus.Failed -> {
                            Text(st.message, color = colors.danger, fontSize = 12.sp)
                        }
                    }
                    receivedPackages.take(6).forEach { file ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(file.name, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 12.sp, color = colors.textPrimary)
                            OutlinedButton(onClick = {
                                onClearInstallStatus()
                                onInstallPackage(file.absolutePath)
                            }) { Text("Install", fontSize = 11.sp) }
                        }
                    }
                }

                // Direct AP encryption switch
                HorizontalDivider(color = colors.border)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Extra Encryption on Direct AP", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = colors.textPrimary)
                        Text("OFF by default for max 2.4 GHz speed", fontSize = 11.sp, color = colors.textMuted)
                    }
                    Switch(checked = encryptDirectAp, onCheckedChange = onEncryptDirectApChange)
                }
            }
        }
    }

    // ==============================================================
    // SHEET 2: BUILT-IN SPEED TEST
    // ==============================================================
    if (activeSheet == ActiveSheet.SPEED_TEST) {
        ModalBottomSheet(
            onDismissRequest = { activeSheet = ActiveSheet.NONE },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = colors.surface,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp)
                    .padding(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text("Link Speed Test", fontSize = 18.sp, fontWeight = FontWeight.Bold, color = colors.textPrimary)
                if (sendForm.hostIp.isBlank()) {
                    Text(
                        text = "Tip: If you are sending from Windows PC to this phone, click Speed Test on the Windows app (this phone responds automatically!). For phone-to-phone testing, select a peer under Pairing first.",
                        color = colors.textSecondary,
                        fontSize = 13.sp,
                    )
                } else {
                    Button(
                        onClick = {
                            onRunSpeedTest(sendForm.hostIp, sendForm.port.toIntOrNull() ?: 47200)
                        },
                        enabled = !speedTesting && !isSending,
                        colors = ButtonDefaults.buttonColors(containerColor = colors.forest, contentColor = colors.forestText),
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(14.dp),
                    ) {
                        Text(if (speedTesting) "Testing Link..." else "Run Speed Test to ${sendForm.connectedName.ifBlank { sendForm.hostIp }}")
                    }
                }

                if (speedError != null) {
                    Text(speedError, color = colors.danger, fontSize = 12.sp)
                }

                if (speedResult != null) {
                    Surface(
                        shape = RoundedCornerShape(16.dp),
                        color = colors.sageSoft,
                        border = BorderStroke(1.dp, colors.sageBorder),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text(
                                text = String.format(Locale.US, "%.1f MB/s · %s", speedResult.mbPerSec, speedResult.linkSummary),
                                color = colors.forest,
                                fontSize = 20.sp,
                                fontWeight = FontWeight.Bold,
                            )
                            Text(
                                text = "1 GB ~${fmtSec(speedResult.est1GbSec)}  ·  5 GB ~${fmtSec(speedResult.est5GbSec)}  ·  10 GB ~${fmtSec(speedResult.est10GbSec)}",
                                color = colors.textPrimary,
                                fontSize = 12.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                            Text(speedResult.tip, color = colors.textSecondary, fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SpeedDonutGauge(
    mbPerSec: Float,
    ringColor: Color,
    trackColor: Color,
    textPrimary: Color,
    textMuted: Color,
    size: Dp,
) {
    val sweep = ((mbPerSec / 120f).coerceIn(0.05f, 1f)) * 360f
    Box(modifier = Modifier.size(size), contentAlignment = Alignment.Center) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val stroke = 9.dp.toPx()
            val inset = stroke / 2f
            val arcSize = Size(this.size.width - stroke, this.size.height - stroke)
            drawArc(
                color = trackColor,
                startAngle = 0f,
                sweepAngle = 360f,
                useCenter = false,
                topLeft = Offset(inset, inset),
                size = arcSize,
                style = Stroke(width = stroke, cap = StrokeCap.Round),
            )
            drawArc(
                color = ringColor,
                startAngle = -90f,
                sweepAngle = if (mbPerSec > 0.05f) sweep else 24f,
                useCenter = false,
                topLeft = Offset(inset, inset),
                size = arcSize,
                style = Stroke(width = stroke, cap = StrokeCap.Round),
            )
        }
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                text = String.format(Locale.US, "%.1f", mbPerSec),
                color = textPrimary,
                fontSize = 24.sp,
                fontWeight = FontWeight.Bold,
            )
            Text(
                text = "MB/s",
                color = textMuted,
                fontSize = 11.sp,
            )
        }
    }
}

@Composable
private fun SparklineCanvas(
    samples: List<Float>,
    lineColor: Color,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier = modifier) {
        val pts = if (samples.all { it <= 0.01f }) {
            // Gentle calm baseline wave when idle
            listOf(2f, 3.2f, 2.8f, 4.1f, 3.6f, 5.2f, 4.7f, 6.0f, 5.4f, 6.8f)
        } else {
            samples
        }
        val maxVal = (pts.maxOrNull() ?: 10f).coerceAtLeast(10f)
        val w = size.width
        val h = size.height
        val pad = 8.dp.toPx()
        val step = w / (pts.size - 1).coerceAtLeast(1)

        val coords = pts.mapIndexed { idx, v ->
            val x = idx * step
            val y = h - pad - (v.coerceAtLeast(0f) / maxVal) * (h - pad * 2)
            Offset(x, y)
        }

        val linePath = Path().apply {
            moveTo(coords.first().x, coords.first().y)
            for (i in 1 until coords.size) {
                val prev = coords[i - 1]
                val cur = coords[i]
                val cx = (prev.x + cur.x) / 2f
                cubicTo(cx, prev.y, cx, cur.y, cur.x, cur.y)
            }
        }
        val fillPath = Path().apply {
            addPath(linePath)
            lineTo(w, h)
            lineTo(0f, h)
            close()
        }

        drawPath(
            path = fillPath,
            brush = Brush.verticalGradient(
                colors = listOf(lineColor.copy(alpha = 0.24f), lineColor.copy(alpha = 0.01f)),
                startY = 0f,
                endY = h,
            ),
        )
        drawPath(
            path = linePath,
            color = lineColor,
            style = Stroke(width = 2.4.dp.toPx(), cap = StrokeCap.Round),
        )
    }
}

@Composable
private fun QueueFileRow(
    title: String,
    subtitle: String,
    progress: Float,
    showControls: Boolean,
    paused: Boolean,
    onTogglePause: () -> Unit,
    onCancel: () -> Unit,
) {
    val colors = LocalRailPipeColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // Mini circular progress ring
        Box(modifier = Modifier.size(34.dp), contentAlignment = Alignment.Center) {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val stroke = 3.5.dp.toPx()
                val inset = stroke / 2f
                val s = Size(size.width - stroke, size.height - stroke)
                drawArc(colors.ringTrack, 0f, 360f, false, Offset(inset, inset), s, style = Stroke(stroke))
                drawArc(
                    colors.sage,
                    -90f,
                    (progress.coerceIn(0.06f, 1f)) * 360f,
                    false,
                    Offset(inset, inset),
                    s,
                    style = Stroke(stroke, cap = StrokeCap.Round),
                )
            }
        }

        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                color = colors.textPrimary,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                color = colors.textMuted,
                fontSize = 11.sp,
            )
        }

        if (showControls) {
            Text(
                text = if (paused) "▶" else "||",
                color = if (paused) colors.sage else colors.textSecondary,
                fontSize = 13.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.clickable { onTogglePause() }.padding(horizontal = 8.dp, vertical = 6.dp),
            )
        }
        Text(
            text = "✕",
            color = colors.textMuted,
            fontSize = 14.sp,
            modifier = Modifier.clickable { onCancel() }.padding(horizontal = 6.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun QrGlyph(color: Color) {
    Canvas(modifier = Modifier.size(20.dp)) {
        val s = size.width
        val stroke = Stroke(width = 1.8.dp.toPx())
        // Three finder corners + dot
        drawRect(color, topLeft = Offset(1f, 1f), size = Size(s * 0.36f, s * 0.36f), style = stroke)
        drawRect(color, topLeft = Offset(s * 0.62f, 1f), size = Size(s * 0.36f, s * 0.36f), style = stroke)
        drawRect(color, topLeft = Offset(1f, s * 0.62f), size = Size(s * 0.36f, s * 0.36f), style = stroke)
        drawRect(color, topLeft = Offset(s * 0.64f, s * 0.64f), size = Size(s * 0.16f, s * 0.16f))
        drawRect(color, topLeft = Offset(s * 0.84f, s * 0.84f), size = Size(s * 0.15f, s * 0.15f))
    }
}

private fun formatBytes(bytes: Long): String {
    if (bytes <= 0L) return "0 B"
    val kb = 1024.0
    val mb = kb * 1024.0
    val gb = mb * 1024.0
    return when {
        bytes >= gb -> String.format(Locale.US, "%.2f GB", bytes / gb)
        bytes >= mb -> String.format(Locale.US, "%.1f MB", bytes / mb)
        bytes >= kb -> String.format(Locale.US, "%.1f KB", bytes / kb)
        else -> "$bytes B"
    }
}

private fun fmtSec(sec: Double): String {
    val s = kotlin.math.ceil(sec).toInt().coerceAtLeast(1)
    if (s < 60) return "${s}s"
    val m = s / 60
    val rem = s % 60
    return "${m}m ${rem}s"
}
