package app.railpipe.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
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

@Composable
fun RailPipeScreen(
    darkTheme: Boolean,
    onToggleTheme: () -> Unit,
    isHosting: Boolean,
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
    var selectedTab by remember { mutableIntStateOf(0) }
    var sendForm by remember { mutableStateOf(SendFormState()) }
    var codeInput by remember { mutableStateOf("") }
    var codeFeedback by remember { mutableStateOf<String?>(null) }
    var showAdvancedSend by remember { mutableStateOf(false) }
    var showAdvancedHost by remember { mutableStateOf(false) }

    // Auto-Connect to a trusted nearby Android host when detected on LAN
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

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.bg),
    ) {
        // Clean Top Bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.surface)
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = "RAILPIPE",
                    color = colors.textPrimary,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    letterSpacing = 1.4.sp,
                )
                Spacer(Modifier.width(10.dp))
                val (badgeLabel, badgeColor) = when {
                    isSending -> "SENDING" to colors.accent
                    isHosting -> "READY" to colors.success
                    else -> "IDLE" to colors.textMuted
                }
                StatusBadge(label = badgeLabel, color = badgeColor)
            }

            Box(
                modifier = Modifier
                    .border(BorderStroke(1.dp, colors.border), RoundedCornerShape(2.dp))
                    .clickable { onToggleTheme() }
                    .padding(horizontal = 10.dp, vertical = 5.dp),
            ) {
                Text(
                    text = if (darkTheme) "LIGHT" else "DARK",
                    color = colors.textSecondary,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFamily = FontFamily.Monospace,
                )
            }
        }

        HorizontalDivider(thickness = 1.dp, color = colors.border)

        // Two simple tabs: Receive (Host) and Send
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.surface)
                .padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            TabSegment(
                label = "RECEIVE / HOST",
                selected = selectedTab == 0,
                onClick = { selectedTab = 0 },
                modifier = Modifier.weight(1f),
            )
            TabSegment(
                label = "SEND FILES",
                selected = selectedTab == 1,
                onClick = { selectedTab = 1 },
                modifier = Modifier.weight(1f),
            )
        }

        HorizontalDivider(thickness = 1.dp, color = colors.border)

        if (!nativeError.isNullOrBlank()) {
            BannerCard(text = nativeError, accentColor = colors.danger, bgColor = colors.dangerSoft)
        } else if (!statusMessage.isNullOrBlank()) {
            BannerCard(text = statusMessage, accentColor = colors.accent, bgColor = colors.accentSoft)
        }

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            if (selectedTab == 0) {
                // ======================================================
                // TAB 0: RECEIVE / HOST (Big 6-Digit Pairing Code)
                // ======================================================
                SectionCard(title = "RECEIVE ON THIS PHONE") {
                    Text(
                        text = "Start Receive so your Windows PC or another Android phone can auto-detect this device or connect with the 6-digit code.",
                        color = colors.textSecondary,
                        fontSize = 12.sp,
                    )
                    Spacer(Modifier.height(10.dp))

                    if (!isHosting) {
                        Button(
                            onClick = onStartHostLan,
                            modifier = Modifier.fillMaxWidth(),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = colors.accent,
                                contentColor = colors.accentText,
                            ),
                        ) {
                            Text("START RECEIVE (WI-FI + USB READY)", fontWeight = FontWeight.SemiBold)
                        }
                        Spacer(Modifier.height(8.dp))
                        OutlinedButton(
                            onClick = onStartHostWithDirectAp,
                            modifier = Modifier.fillMaxWidth(),
                            border = BorderStroke(1.dp, colors.borderStrong),
                        ) {
                            Text("START OFFLINE DIRECT AP (5 GHZ FIRST)", color = colors.textPrimary)
                        }
                    } else {
                        OutlinedButton(
                            onClick = onStopHost,
                            modifier = Modifier.fillMaxWidth(),
                            border = BorderStroke(1.dp, colors.danger),
                        ) {
                            Text("STOP RECEIVING", color = colors.danger, fontWeight = FontWeight.SemiBold)
                        }
                    }

                    if (!directApState.error.isNullOrBlank()) {
                        Spacer(Modifier.height(6.dp))
                        Text(directApState.error, color = colors.danger, fontSize = 12.sp)
                    }
                }

                if (isHosting && pairingInfo != null) {
                    val code = remember(pairingInfo.sessionIdHex) {
                        RailPipeBridge.pairingCodeFromSessionHex(pairingInfo.sessionIdHex)
                    }

                    SectionCard(title = "INSTANT 6-DIGIT PAIRING CODE") {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(colors.surfaceAlt, RoundedCornerShape(2.dp))
                                .border(BorderStroke(1.dp, colors.borderStrong), RoundedCornerShape(2.dp))
                                .padding(horizontal = 16.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Column {
                                Text(
                                    text = code,
                                    color = colors.textPrimary,
                                    fontSize = 30.sp,
                                    fontWeight = FontWeight.Bold,
                                    fontFamily = FontFamily.Monospace,
                                    letterSpacing = 3.sp,
                                )
                                Text(
                                    text = "Type this code on Windows or another Android",
                                    color = colors.textMuted,
                                    fontSize = 11.sp,
                                )
                            }
                            OutlinedButton(
                                onClick = { clipboard.setText(AnnotatedString(code)) },
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                            ) {
                                Text("COPY", fontSize = 11.sp, color = colors.textPrimary)
                            }
                        }

                        Spacer(Modifier.height(12.dp))
                        Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                            QrCodeView(payload = pairingInfo.qrUri, size = 164.dp)
                        }

                        Spacer(Modifier.height(10.dp))
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = "Address: ${pairingInfo.hostIp}:${pairingInfo.port}",
                                color = colors.textMuted,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                            Text(
                                text = "COPY QR URI",
                                color = colors.accent,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.clickable {
                                    clipboard.setText(AnnotatedString(pairingInfo.qrUri))
                                },
                            )
                        }

                        if (!pairingInfo.ssid.isNullOrBlank()) {
                            Spacer(Modifier.height(6.dp))
                            Text(
                                text = "Direct AP: ${pairingInfo.ssid} (${pairingInfo.bandGhz ?: "2.4"} GHz)",
                                color = colors.success,
                                fontSize = 12.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                        }
                    }
                }

                // Received APKs / Bundles quick installer
                SectionCard(title = "RECEIVED APKS & PACKAGES (${receivedPackages.size})") {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "Tap any received .apk, .apks, or .xapk to install.",
                            color = colors.textMuted,
                            fontSize = 11.sp,
                        )
                        Text(
                            text = "REFRESH",
                            color = colors.accent,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clickable { onRefreshReceived() },
                        )
                    }

                    when (val st = installStatus) {
                        is InstallStatus.Idle -> {}
                        is InstallStatus.Preparing -> {
                            Spacer(Modifier.height(8.dp))
                            Text(text = "Preparing ${st.label}...", color = colors.textSecondary, fontSize = 12.sp)
                        }
                        is InstallStatus.Streaming -> {
                            Spacer(Modifier.height(8.dp))
                            Text(text = "Streaming ${st.entry} (${st.label})...", color = colors.textSecondary, fontSize = 12.sp)
                        }
                        is InstallStatus.PendingUserAction -> {
                            Spacer(Modifier.height(8.dp))
                            Text(text = "Confirm install prompt for ${st.label}.", color = colors.accent, fontSize = 12.sp)
                        }
                        is InstallStatus.NeedsPermission -> {
                            Spacer(Modifier.height(8.dp))
                            Text(text = "Allow installing apps from RailPipe to continue.", color = colors.warning, fontSize = 12.sp)
                            Spacer(Modifier.height(6.dp))
                            OutlinedButton(onClick = onOpenInstallPermission) {
                                Text("ALLOW INSTALL UNKNOWN APPS", fontSize = 11.sp)
                            }
                        }
                        is InstallStatus.Success -> {
                            Spacer(Modifier.height(8.dp))
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(text = st.message, color = colors.success, fontSize = 12.sp, modifier = Modifier.weight(1f))
                                Text(
                                    text = "DISMISS",
                                    color = colors.textMuted,
                                    fontSize = 10.sp,
                                    modifier = Modifier.clickable { onClearInstallStatus() },
                                )
                            }
                        }
                        is InstallStatus.Failed -> {
                            Spacer(Modifier.height(8.dp))
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(text = st.message, color = colors.danger, fontSize = 12.sp, modifier = Modifier.weight(1f))
                                Text(
                                    text = "DISMISS",
                                    color = colors.textMuted,
                                    fontSize = 10.sp,
                                    modifier = Modifier.clickable { onClearInstallStatus() },
                                )
                            }
                        }
                    }

                    if (receivedPackages.isNotEmpty()) {
                        Spacer(Modifier.height(8.dp))
                        receivedPackages.take(10).forEach { file ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 4.dp)
                                    .border(BorderStroke(1.dp, colors.border), RoundedCornerShape(2.dp))
                                    .padding(10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = file.name,
                                        color = colors.textPrimary,
                                        fontSize = 12.sp,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = formatBytes(file.length()),
                                        color = colors.textMuted,
                                        fontSize = 11.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                }
                                OutlinedButton(
                                    onClick = {
                                        onClearInstallStatus()
                                        onInstallPackage(file.absolutePath)
                                    },
                                    contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                                ) {
                                    Text("INSTALL", fontSize = 11.sp)
                                }
                            }
                        }
                    }
                }

                // Collapsible Host Options
                Text(
                    text = if (showAdvancedHost) "HIDE HOST OPTIONS ▲" else "HOST OPTIONS (ENCRYPTION) ▼",
                    color = colors.textMuted,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clickable { showAdvancedHost = !showAdvancedHost },
                )
                if (showAdvancedHost) {
                    SectionCard(title = "DIRECT AP SECURITY") {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text("Extra App Encryption on Direct AP", color = colors.textPrimary, fontSize = 12.sp)
                                Text(
                                    "OFF by default for max 2.4 GHz speed (WPA2/WPA3 already protects Direct AP).",
                                    color = colors.textMuted,
                                    fontSize = 11.sp,
                                )
                            }
                            Switch(checked = encryptDirectAp, onCheckedChange = onEncryptDirectApChange)
                        }
                    }
                }
            } else {
                // ======================================================
                // TAB 1: SEND FILES (6-Digit Code + Auto-Detect + Speed Test)
                // ======================================================
                SectionCard(title = "1. INSTANT PAIRING CODE") {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        OutlinedTextField(
                            value = codeInput,
                            onValueChange = { raw ->
                                val d = raw.filter { it.isDigit() }.take(6)
                                codeInput = if (d.length <= 3) d else "${d.substring(0, 3)}-${d.substring(3)}"
                                codeFeedback = null
                            },
                            placeholder = { Text("482-917") },
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.weight(1f),
                            colors = OutlinedTextFieldDefaults.colors(
                                focusedBorderColor = colors.accent,
                                unfocusedBorderColor = colors.border,
                            ),
                        )
                        Button(
                            onClick = {
                                val normalized = codeInput.filter { it.isDigit() }
                                val formatted = if (normalized.length == 6) {
                                    "${normalized.substring(0, 3)}-${normalized.substring(3)}"
                                } else ""
                                val hit = lanPeers.firstOrNull { it.pairingCode == formatted }
                                if (hit != null) {
                                    sendForm = sendForm.copy(
                                        hostIp = hit.ip,
                                        port = hit.port.toString(),
                                        securityMode = hit.securityMode,
                                        connectedName = hit.deviceName,
                                    )
                                    codeFeedback = "Connected to ${hit.deviceName}"
                                } else {
                                    onScanPeers()
                                    codeFeedback = "Scanning for $formatted... tap Connect again in 2s."
                                }
                            },
                            enabled = codeInput.filter { it.isDigit() }.length == 6,
                        ) {
                            Text("CONNECT")
                        }
                    }
                    if (codeFeedback != null) {
                        Spacer(Modifier.height(6.dp))
                        Text(codeFeedback!!, color = colors.accent, fontSize = 12.sp)
                    }
                }

                // Auto-Detected Nearby Devices
                SectionCard(title = "NEARBY DEVICES (AUTO-DETECT)") {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = if (lanPeers.isEmpty()) "Listening on Wi-Fi..." else "${lanPeers.size} device(s) found",
                            color = colors.textMuted,
                            fontSize = 11.sp,
                        )
                        Text(
                            text = if (scanningPeers) "SCANNING..." else "REFRESH",
                            color = colors.accent,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.clickable { onScanPeers() },
                        )
                    }
                    Spacer(Modifier.height(8.dp))

                    if (lanPeers.isEmpty()) {
                        Text(
                            text = "Open Receive / Host on the other phone on the same Wi-Fi.",
                            color = colors.textMuted,
                            fontSize = 12.sp,
                        )
                    } else {
                        lanPeers.forEach { peer ->
                            val isSelected = sendForm.hostIp == peer.ip
                            val isAuto = autoConnectDevices.contains(peer.deviceName)
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 4.dp)
                                    .background(if (isSelected) colors.successSoft else colors.surfaceAlt)
                                    .border(
                                        BorderStroke(1.dp, if (isSelected) colors.success else colors.border),
                                        RoundedCornerShape(2.dp),
                                    )
                                    .padding(10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(peer.deviceName, color = colors.textPrimary, fontWeight = FontWeight.SemiBold, fontSize = 13.sp)
                                    Text(
                                        text = buildString {
                                            append(peer.pipeKind)
                                            if (peer.pairingCode != null) append(" • Code ${peer.pairingCode}")
                                        },
                                        color = colors.textMuted,
                                        fontSize = 11.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                }
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Text(
                                        text = if (isAuto) "AUTO ✓" else "AUTO",
                                        color = if (isAuto) colors.success else colors.textMuted,
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.Bold,
                                        modifier = Modifier
                                            .border(BorderStroke(1.dp, colors.border), RoundedCornerShape(2.dp))
                                            .clickable { onToggleAutoConnect(peer.deviceName) }
                                            .padding(horizontal = 6.dp, vertical = 4.dp),
                                    )
                                    Button(
                                        onClick = {
                                            sendForm = sendForm.copy(
                                                hostIp = peer.ip,
                                                port = peer.port.toString(),
                                                securityMode = peer.securityMode,
                                                connectedName = peer.deviceName,
                                            )
                                        },
                                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                                    ) {
                                        Text(if (isSelected) "SELECTED" else "CONNECT", fontSize = 11.sp)
                                    }
                                }
                            }
                        }
                    }
                }

                // Built-in Speed Test Card
                if (sendForm.hostIp.isNotBlank()) {
                    SectionCard(title = "2. LINK SPEED TEST (${sendForm.connectedName.ifBlank { sendForm.hostIp }})") {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = if (speedTesting) "Measuring live throughput..." else "Check approx speed before sending",
                                color = colors.textSecondary,
                                fontSize = 12.sp,
                            )
                            Button(
                                onClick = {
                                    onRunSpeedTest(sendForm.hostIp, sendForm.port.toIntOrNull() ?: 47200)
                                },
                                enabled = !speedTesting && !isSending,
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp),
                            ) {
                                Text(if (speedTesting) "TESTING..." else "TEST SPEED", fontSize = 11.sp)
                            }
                        }

                        if (speedError != null) {
                            Spacer(Modifier.height(6.dp))
                            Text(speedError, color = colors.danger, fontSize = 12.sp)
                        }

                        if (speedResult != null) {
                            Spacer(Modifier.height(10.dp))
                            Text(
                                text = String.format(Locale.US, "%.1f MB/s  •  %s", speedResult.mbPerSec, speedResult.linkSummary),
                                color = colors.success,
                                fontSize = 18.sp,
                                fontWeight = FontWeight.Bold,
                                fontFamily = FontFamily.Monospace,
                            )
                            Spacer(Modifier.height(4.dp))
                            Text(
                                text = "Est: 1 GB ~${fmtSec(speedResult.est1GbSec)}  |  5 GB ~${fmtSec(speedResult.est5GbSec)}  |  10 GB ~${fmtSec(speedResult.est10GbSec)}",
                                color = colors.textPrimary,
                                fontSize = 12.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                            Spacer(Modifier.height(4.dp))
                            Text(speedResult.tip, color = colors.textMuted, fontSize = 11.sp)
                        }
                    }
                }

                // Pick & Send Files
                SectionCard(title = "3. PICK & SEND FILES") {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = onPickFiles, enabled = !isSending, modifier = Modifier.weight(1f)) {
                            Text("PICK FILES (${pickedFiles.size})")
                        }
                        if (pickedFiles.isNotEmpty() && !isSending) {
                            OutlinedButton(onClick = onClearFiles) { Text("CLEAR") }
                        }
                    }
                    if (pickedFiles.isNotEmpty()) {
                        val total = pickedFiles.sumOf { it.sizeBytes }
                        Spacer(Modifier.height(6.dp))
                        Text(
                            text = "${pickedFiles.size} file(s) selected • ${formatBytes(total)}",
                            color = colors.textSecondary,
                            fontSize = 12.sp,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                    Spacer(Modifier.height(10.dp))
                    if (!isSending) {
                        Button(
                            onClick = { onSendFiles(sendForm) },
                            enabled = pickedFiles.isNotEmpty() && sendForm.hostIp.isNotBlank(),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                if (sendForm.hostIp.isBlank()) "SELECT A DEVICE FIRST"
                                else "SEND NOW TO ${sendForm.connectedName.ifBlank { sendForm.hostIp }}",
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    } else {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                            OutlinedButton(onClick = onPause, modifier = Modifier.weight(1f)) { Text("PAUSE") }
                            OutlinedButton(onClick = onResume, modifier = Modifier.weight(1f)) { Text("RESUME") }
                            OutlinedButton(onClick = onCancel, modifier = Modifier.weight(1f)) {
                                Text("CANCEL", color = colors.danger)
                            }
                        }
                    }
                }

                // Live Telemetry Card
                if (telemetry != null && (isSending || telemetry.totalBytes > 0UL)) {
                    val progress = if (telemetry.totalBytes > 0UL) {
                        (telemetry.effectiveBytesTransferred.toFloat() / telemetry.totalBytes.toFloat()).coerceIn(0f, 1f)
                    } else 0f
                    SectionCard(title = "LIVE TRANSFER (${telemetry.state})") {
                        Text(
                            text = String.format(
                                Locale.US,
                                "%.1f MB/s wire  (%.1f MB/s effective)",
                                telemetry.combinedWireBps / (1024.0 * 1024.0),
                                telemetry.effectiveBps / (1024.0 * 1024.0),
                            ),
                            color = colors.textPrimary,
                            fontSize = 15.sp,
                            fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace,
                        )
                        Spacer(Modifier.height(8.dp))
                        LinearProgressIndicator(
                            progress = { progress },
                            modifier = Modifier.fillMaxWidth().height(8.dp),
                        )
                        Spacer(Modifier.height(6.dp))
                        Text(
                            text = "${formatBytes(telemetry.effectiveBytesTransferred.toLong())} / ${formatBytes(telemetry.totalBytes.toLong())}",
                            color = colors.textMuted,
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                }

                if (lastOutcome != null && !isSending) {
                    SectionCard(title = "LAST TRANSFER SUMMARY") {
                        Text(
                            text = "${lastOutcome.totalFiles} file(s) • ${formatBytes(lastOutcome.totalBytes.toLong())} • " +
                                String.format(Locale.US, "%.1f MB/s effective", lastOutcome.effectiveBps / (1024.0 * 1024.0)),
                            color = colors.success,
                            fontSize = 12.sp,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                }

                // Collapsible Advanced / Manual IP & Direct AP Section
                Text(
                    text = if (showAdvancedSend) "HIDE ADVANCED / MANUAL IP ▲" else "ADVANCED: QR URI, DIRECT AP & MANUAL IP ▼",
                    color = colors.textMuted,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clickable { showAdvancedSend = !showAdvancedSend },
                )
                if (showAdvancedSend) {
                    SectionCard(title = "MANUAL / OFFLINE DIRECT AP") {
                        OutlinedTextField(
                            value = sendForm.pairingUri,
                            onValueChange = { sendForm = sendForm.copy(pairingUri = it) },
                            label = { Text("Paste railpipe://pair?... URI") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Spacer(Modifier.height(6.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedButton(onClick = {
                                val parsed = onParseQr(sendForm.pairingUri)
                                if (parsed != null) {
                                    sendForm = sendForm.copy(
                                        hostIp = parsed.hostIp,
                                        port = parsed.port.toString(),
                                        securityMode = parsed.securityMode,
                                        qrSecretHex = parsed.secretHex,
                                        ssid = parsed.ssid.orEmpty(),
                                        passphrase = parsed.passphrase.orEmpty(),
                                        connectedName = parsed.deviceName,
                                    )
                                }
                            }) { Text("PARSE URI") }
                            if (sendForm.ssid.isNotBlank()) {
                                OutlinedButton(onClick = {
                                    onJoinDirectAp(sendForm.ssid, sendForm.passphrase)
                                }) { Text("JOIN DIRECT AP") }
                            }
                            if (clientApState.connected) {
                                OutlinedButton(onClick = onDisconnectDirectAp) { Text("LEAVE AP") }
                            }
                        }
                        Spacer(Modifier.height(8.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedTextField(
                                value = sendForm.hostIp,
                                onValueChange = { sendForm = sendForm.copy(hostIp = it) },
                                label = { Text("Host IP") },
                                singleLine = true,
                                modifier = Modifier.weight(1.4f),
                            )
                            OutlinedTextField(
                                value = sendForm.port,
                                onValueChange = { sendForm = sendForm.copy(port = it) },
                                label = { Text("Port") },
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                modifier = Modifier.weight(0.8f),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SectionCard(
    title: String,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalRailPipeColors.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.surface, RoundedCornerShape(2.dp))
            .border(BorderStroke(1.dp, colors.border), RoundedCornerShape(2.dp))
            .padding(14.dp),
    ) {
        Text(
            text = title,
            color = colors.textMuted,
            fontSize = 11.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
            letterSpacing = 0.8.sp,
        )
        Spacer(Modifier.height(8.dp))
        content()
    }
}

@Composable
private fun StatusBadge(label: String, color: Color) {
    Box(
        modifier = Modifier
            .border(BorderStroke(1.dp, color), RoundedCornerShape(2.dp))
            .padding(horizontal = 6.dp, vertical = 2.dp),
    ) {
        Text(
            text = label,
            color = color,
            fontSize = 10.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun TabSegment(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalRailPipeColors.current
    Box(
        modifier = modifier
            .background(if (selected) colors.accent else colors.surfaceAlt, RoundedCornerShape(2.dp))
            .border(BorderStroke(1.dp, if (selected) colors.accent else colors.border), RoundedCornerShape(2.dp))
            .clickable { onClick() }
            .padding(vertical = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = if (selected) colors.accentText else colors.textSecondary,
            fontSize = 12.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun BannerCard(text: String, accentColor: Color, bgColor: Color) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .background(bgColor)
            .padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Text(text = text, color = accentColor, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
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
