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
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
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
import app.railpipe.core.DirectApClientState
import app.railpipe.core.DirectApState
import app.railpipe.core.InstallStatus
import app.railpipe.core.PickedFile
import app.railpipe.core.RailPipeBridge
import uniffi.railpipe_ffi.FfiFileProgress
import uniffi.railpipe_ffi.FfiPairingInfo
import uniffi.railpipe_ffi.FfiSessionOutcome
import uniffi.railpipe_ffi.FfiTelemetrySnapshot
import java.io.File
import java.util.Locale

data class SendFormState(
    val pairingUri: String = "",
    val hostIp: String = RailPipeBridge.DEFAULT_GO_IP,
    val port: String = RailPipeBridge.DEFAULT_TCP_PORT.toString(),
    val adbPort: String = "",
    val securityMode: String = "ap_plain",
    val qrSecretHex: String = "",
    val ssid: String = "",
    val passphrase: String = "",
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
    onEncryptDirectApChange: (Boolean) -> Unit,
    onStartHostWithDirectAp: () -> Unit,
    onStartHostTcpOnly: () -> Unit,
    onStopHost: () -> Unit,
    onPickFiles: () -> Unit,
    onClearFiles: () -> Unit,
    onParseQr: (String) -> FfiPairingInfo?,
    onJoinDirectAp: (ssid: String, passphrase: String) -> Unit,
    onDisconnectDirectAp: () -> Unit,
    onSendFiles: (SendFormState) -> Unit,
    onAttachUsbPipe: (hostIp: String, port: UShort) -> Unit,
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
    var selectedTab by remember { mutableIntStateOf(0) }
    var sendForm by remember { mutableStateOf(SendFormState()) }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.bg),
    ) {
        // Minimalist top bar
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
                val badgeLabel = when {
                    isSending -> "SENDING"
                    isHosting -> "HOSTING"
                    else -> "IDLE"
                }
                val badgeColor = when {
                    isSending -> colors.accent
                    isHosting -> colors.success
                    else -> colors.textMuted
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

        // Rectangular segmented tab bar
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.surface)
                .padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            TabSegment(
                label = "HOST / RECEIVE",
                selected = selectedTab == 0,
                onClick = { selectedTab = 0 },
                modifier = Modifier.weight(1f),
            )
            TabSegment(
                label = "SEND",
                selected = selectedTab == 1,
                onClick = { selectedTab = 1 },
                modifier = Modifier.weight(1f),
            )
        }

        HorizontalDivider(thickness = 1.dp, color = colors.border)

        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (nativeError != null) {
                NoticeBanner(
                    title = "NATIVE ENGINE",
                    message = nativeError,
                    borderColor = colors.warning,
                    bgColor = colors.warningSoft,
                    textColor = colors.warning,
                )
            }

            if (!statusMessage.isNullOrBlank() && statusMessage != nativeError) {
                NoticeBanner(
                    title = "STATUS",
                    message = statusMessage,
                    borderColor = colors.borderStrong,
                    bgColor = colors.surfaceAlt,
                    textColor = colors.textSecondary,
                )
            }

            if (selectedTab == 0) {
                HostReceiveTab(
                    isHosting = isHosting,
                    directApState = directApState,
                    pairingInfo = pairingInfo,
                    encryptDirectAp = encryptDirectAp,
                    receivedPackages = receivedPackages,
                    installStatus = installStatus,
                    onEncryptDirectApChange = onEncryptDirectApChange,
                    onStartHostWithDirectAp = onStartHostWithDirectAp,
                    onStartHostTcpOnly = onStartHostTcpOnly,
                    onStopHost = onStopHost,
                    onInstallPackage = onInstallPackage,
                    onOpenInstallPermission = onOpenInstallPermission,
                    onRefreshReceived = onRefreshReceived,
                    onClearInstallStatus = onClearInstallStatus,
                )
            } else {
                SendTab(
                    form = sendForm,
                    onFormChange = { sendForm = it },
                    pickedFiles = pickedFiles,
                    clientApState = clientApState,
                    telemetry = telemetry,
                    lastOutcome = lastOutcome,
                    isSending = isSending,
                    receivedPackages = receivedPackages,
                    installStatus = installStatus,
                    onPickFiles = onPickFiles,
                    onClearFiles = onClearFiles,
                    onParseQr = onParseQr,
                    onJoinDirectAp = onJoinDirectAp,
                    onDisconnectDirectAp = onDisconnectDirectAp,
                    onSendFiles = { onSendFiles(sendForm) },
                    onAttachUsbPipe = onAttachUsbPipe,
                    onPause = onPause,
                    onResume = onResume,
                    onCancel = onCancel,
                    onInstallPackage = onInstallPackage,
                    onOpenInstallPermission = onOpenInstallPermission,
                    onRefreshReceived = onRefreshReceived,
                    onClearInstallStatus = onClearInstallStatus,
                )
            }

            Spacer(Modifier.height(12.dp))
        }
    }
}

@Composable
private fun HostReceiveTab(
    isHosting: Boolean,
    directApState: DirectApState,
    pairingInfo: FfiPairingInfo?,
    encryptDirectAp: Boolean,
    receivedPackages: List<File>,
    installStatus: InstallStatus,
    onEncryptDirectApChange: (Boolean) -> Unit,
    onStartHostWithDirectAp: () -> Unit,
    onStartHostTcpOnly: () -> Unit,
    onStopHost: () -> Unit,
    onInstallPackage: (String) -> Unit,
    onOpenInstallPermission: () -> Unit,
    onRefreshReceived: () -> Unit,
    onClearInstallStatus: () -> Unit,
) {
    val colors = LocalRailPipeColors.current
    val clipboard = LocalClipboardManager.current

    RectCard(title = "DIRECT AP HOST (PORT 47200)") {
        Text(
            text = "Android hosts TCP 47200 (zero Windows firewall popups). Prefers 5 GHz Wi-Fi Direct with automatic 2.4 GHz fallback.",
            color = colors.textMuted,
            fontSize = 12.sp,
            lineHeight = 16.sp,
        )

        Spacer(Modifier.height(10.dp))

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.surfaceAlt, RoundedCornerShape(2.dp))
                .border(BorderStroke(1.dp, colors.border), RoundedCornerShape(2.dp))
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "Encrypt Direct AP",
                    color = colors.textPrimary,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                )
                Text(
                    text = if (encryptDirectAp) "ChaCha20-Poly1305 ON" else "OFF for max 2.4 GHz speed (Shared LAN auto-ON)",
                    color = colors.textMuted,
                    fontSize = 11.sp,
                )
            }
            Switch(
                checked = encryptDirectAp,
                onCheckedChange = onEncryptDirectApChange,
                colors = SwitchDefaults.colors(
                    checkedThumbColor = colors.accentText,
                    checkedTrackColor = colors.accent,
                    uncheckedThumbColor = colors.textMuted,
                    uncheckedTrackColor = colors.bg,
                    uncheckedBorderColor = colors.borderStrong,
                ),
            )
        }

        Spacer(Modifier.height(10.dp))

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!isHosting) {
                PrimaryButton(
                    text = if (directApState.starting) "STARTING..." else "START DIRECT AP",
                    enabled = !directApState.starting,
                    onClick = onStartHostWithDirectAp,
                    modifier = Modifier.weight(1f),
                )
                SecondaryButton(
                    text = "TCP ONLY",
                    onClick = onStartHostTcpOnly,
                )
            } else {
                DangerButton(
                    text = "STOP HOST",
                    onClick = onStopHost,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }

        if (directApState.error != null) {
            Spacer(Modifier.height(8.dp))
            Text(
                text = directApState.error,
                color = colors.warning,
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace,
            )
        }

        if (isHosting || directApState.active) {
            Spacer(Modifier.height(10.dp))
            HorizontalDivider(thickness = 1.dp, color = colors.border)
            Spacer(Modifier.height(8.dp))
            KeyValueRow("Endpoint", "${pairingInfo?.hostIp ?: directApState.groupOwnerIp}:${pairingInfo?.port ?: RailPipeBridge.DEFAULT_TCP_PORT}")
            KeyValueRow("Band", directApState.bandGhz?.let { "$it GHz" } ?: pairingInfo?.bandGhz?.let { "$it GHz" } ?: "LAN / USB")
            directApState.ssid?.let { KeyValueRow("SSID", it) }
            directApState.passphrase?.let { KeyValueRow("Passphrase", it) }
            pairingInfo?.securityMode?.let { KeyValueRow("Security", it) }
        }
    }

    if (pairingInfo != null) {
        RectCard(title = "PAIRING QR CODE") {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                QrCodeView(payload = pairingInfo.qrUri, size = 196.dp)
                Spacer(Modifier.height(10.dp))
                Text(
                    text = pairingInfo.qrUri,
                    color = colors.textMuted,
                    fontSize = 10.sp,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(8.dp))
                SecondaryButton(
                    text = "COPY PAIRING URI",
                    onClick = { clipboard.setText(AnnotatedString(pairingInfo.qrUri)) },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }

    InstallStatusCard(
        installStatus = installStatus,
        receivedPackages = receivedPackages,
        onInstallPackage = onInstallPackage,
        onOpenInstallPermission = onOpenInstallPermission,
        onRefreshReceived = onRefreshReceived,
        onClearInstallStatus = onClearInstallStatus,
    )
}

@Composable
private fun SendTab(
    form: SendFormState,
    onFormChange: (SendFormState) -> Unit,
    pickedFiles: List<PickedFile>,
    clientApState: DirectApClientState,
    telemetry: FfiTelemetrySnapshot?,
    lastOutcome: FfiSessionOutcome?,
    isSending: Boolean,
    receivedPackages: List<File>,
    installStatus: InstallStatus,
    onPickFiles: () -> Unit,
    onClearFiles: () -> Unit,
    onParseQr: (String) -> FfiPairingInfo?,
    onJoinDirectAp: (ssid: String, passphrase: String) -> Unit,
    onDisconnectDirectAp: () -> Unit,
    onSendFiles: () -> Unit,
    onAttachUsbPipe: (hostIp: String, port: UShort) -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onCancel: () -> Unit,
    onInstallPackage: (String) -> Unit,
    onOpenInstallPermission: () -> Unit,
    onRefreshReceived: () -> Unit,
    onClearInstallStatus: () -> Unit,
) {
    val colors = LocalRailPipeColors.current

    RectCard(title = "PAIR / CONNECT") {
        CompactTextField(
            value = form.pairingUri,
            onValueChange = { onFormChange(form.copy(pairingUri = it)) },
            label = "Pairing URI (railpipe://pair?...)",
            singleLine = true,
        )
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton(
                text = "PARSE URI",
                onClick = {
                    val info = onParseQr(form.pairingUri)
                    if (info != null) {
                        onFormChange(
                            form.copy(
                                hostIp = info.hostIp,
                                port = info.port.toString(),
                                securityMode = info.securityMode,
                                qrSecretHex = info.secretHex,
                                ssid = info.ssid.orEmpty(),
                                passphrase = info.passphrase.orEmpty(),
                            )
                        )
                    }
                },
                modifier = Modifier.weight(1f),
            )
            if (clientApState.connected) {
                SecondaryButton(
                    text = "LEAVE AP",
                    onClick = onDisconnectDirectAp,
                    modifier = Modifier.weight(1f),
                )
            } else {
                SecondaryButton(
                    text = if (clientApState.connecting) "JOINING..." else "JOIN AP",
                    enabled = form.ssid.isNotBlank() && !clientApState.connecting,
                    onClick = { onJoinDirectAp(form.ssid, form.passphrase) },
                    modifier = Modifier.weight(1f),
                )
            }
        }

        if (clientApState.connected || clientApState.error != null) {
            Spacer(Modifier.height(6.dp))
            Text(
                text = if (clientApState.connected) "Joined Direct AP: ${clientApState.ssid}" else (clientApState.error ?: ""),
                color = if (clientApState.connected) colors.success else colors.warning,
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace,
            )
        }

        Spacer(Modifier.height(10.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            CompactTextField(
                value = form.hostIp,
                onValueChange = { onFormChange(form.copy(hostIp = it)) },
                label = "Host IP",
                singleLine = true,
                modifier = Modifier.weight(1.4f),
            )
            CompactTextField(
                value = form.port,
                onValueChange = { onFormChange(form.copy(port = it)) },
                label = "Port",
                singleLine = true,
                keyboardType = KeyboardType.Number,
                modifier = Modifier.weight(0.8f),
            )
            CompactTextField(
                value = form.adbPort,
                onValueChange = { onFormChange(form.copy(adbPort = it)) },
                label = "ADB Port",
                singleLine = true,
                keyboardType = KeyboardType.Number,
                modifier = Modifier.weight(0.8f),
            )
        }

        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf(
                "ap_plain" to "AP PLAIN",
                "ap_enc" to "AP ENC",
                "lan_enc" to "LAN ENC",
            ).forEach { (mode, label) ->
                TabSegment(
                    label = label,
                    selected = form.securityMode == mode,
                    onClick = { onFormChange(form.copy(securityMode = mode)) },
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }

    RectCard(title = "FILES (ZERO-COPY DETACHED FD)") {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton(
                text = "PICK FILES",
                onClick = onPickFiles,
                modifier = Modifier.weight(1f),
            )
            SecondaryButton(
                text = "CLEAR (${pickedFiles.size})",
                enabled = pickedFiles.isNotEmpty() && !isSending,
                onClick = onClearFiles,
            )
        }

        if (pickedFiles.isNotEmpty()) {
            Spacer(Modifier.height(8.dp))
            pickedFiles.take(6).forEach { f ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 3.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = f.displayName,
                        color = colors.textPrimary,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        text = formatBytes(f.sizeBytes),
                        color = colors.textMuted,
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                    )
                }
            }
            if (pickedFiles.size > 6) {
                Text(
                    text = "+ ${pickedFiles.size - 6} more file(s)",
                    color = colors.textMuted,
                    fontSize = 11.sp,
                )
            }
        }

        Spacer(Modifier.height(10.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryButton(
                text = if (isSending) "SENDING..." else "SEND FILES",
                enabled = pickedFiles.isNotEmpty() && !isSending,
                onClick = onSendFiles,
                modifier = Modifier.weight(1f),
            )
            SecondaryButton(
                text = "ATTACH USB",
                enabled = isSending && form.adbPort.toUShortOrNull() != null,
                onClick = {
                    val p = form.adbPort.toUShortOrNull() ?: return@SecondaryButton
                    onAttachUsbPipe("127.0.0.1", p)
                },
            )
        }

        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SecondaryButton(text = "PAUSE", onClick = onPause, modifier = Modifier.weight(1f))
            SecondaryButton(text = "RESUME", onClick = onResume, modifier = Modifier.weight(1f))
            DangerButton(text = "CANCEL", onClick = onCancel, modifier = Modifier.weight(1f))
        }
    }

    // Live per-pipe speed telemetry cards
    val wifiBps = telemetry?.pipes
        ?.filter { it.pipeKind.contains("Wi-Fi", ignoreCase = true) || it.label.contains("wifi", ignoreCase = true) }
        ?.sumOf { it.wireBps } ?: 0.0
    val usbBps = telemetry?.pipes
        ?.filter { it.pipeKind.contains("USB", ignoreCase = true) || it.label.contains("usb", ignoreCase = true) || it.label.contains("adb", ignoreCase = true) }
        ?.sumOf { it.wireBps } ?: 0.0
    val combinedBps = telemetry?.combinedWireBps ?: lastOutcome?.combinedWireBps ?: 0.0
    val effectiveBps = telemetry?.effectiveBps ?: lastOutcome?.effectiveBps ?: 0.0

    RectCard(title = "LIVE TELEMETRY") {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MetricTile("WI-FI", formatMbs(wifiBps), Modifier.weight(1f))
            MetricTile("USB (ADB)", formatMbs(usbBps), Modifier.weight(1f))
        }
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MetricTile("COMBINED WIRE", formatMbs(combinedBps), Modifier.weight(1f))
            MetricTile("EFFECTIVE", formatMbs(effectiveBps), Modifier.weight(1f), highlight = true)
        }

        if (telemetry != null) {
            Spacer(Modifier.height(10.dp))
            KeyValueRow("State", telemetry.state)
            KeyValueRow(
                "Saved (Z/Δ/Dedup)",
                "${formatBytes(telemetry.bytesSavedCompression.toLong())} / ${formatBytes(telemetry.bytesSavedDelta.toLong())} / ${formatBytes(telemetry.bytesSavedDedup.toLong())}",
            )
            KeyValueRow(
                "Tail-Race / Failover / Dups",
                "${telemetry.tailRaceWins} / ${telemetry.failoverRequeues} / ${telemetry.duplicatesDiscarded}",
            )
            telemetry.etaMs?.let { KeyValueRow("ETA", "${it / 1000uL}s") }
        } else if (lastOutcome != null) {
            Spacer(Modifier.height(10.dp))
            KeyValueRow("Completed", "${lastOutcome.totalFiles} file(s) in ${lastOutcome.elapsedMs} ms")
            KeyValueRow("Dedup Skipped", "${lastOutcome.dedupSkippedFiles}")
        }
    }

    if (telemetry != null && telemetry.files.isNotEmpty()) {
        RectCard(title = "FILE PROGRESS (${telemetry.files.size})") {
            telemetry.files.forEachIndexed { idx, file ->
                if (idx > 0) {
                    Spacer(Modifier.height(8.dp))
                    HorizontalDivider(thickness = 1.dp, color = colors.border)
                    Spacer(Modifier.height(8.dp))
                }
                FileProgressRow(file)
            }
        }
    }

    if (receivedPackages.isNotEmpty() || installStatus !is InstallStatus.Idle) {
        InstallStatusCard(
            installStatus = installStatus,
            receivedPackages = receivedPackages,
            onInstallPackage = onInstallPackage,
            onOpenInstallPermission = onOpenInstallPermission,
            onRefreshReceived = onRefreshReceived,
            onClearInstallStatus = onClearInstallStatus,
        )
    }
}

@Composable
private fun InstallStatusCard(
    installStatus: InstallStatus,
    receivedPackages: List<File>,
    onInstallPackage: (String) -> Unit,
    onOpenInstallPermission: () -> Unit,
    onRefreshReceived: () -> Unit,
    onClearInstallStatus: () -> Unit,
) {
    val colors = LocalRailPipeColors.current

    RectCard(
        title = "APK / SPLIT-APK INSTALLER",
        trailing = {
            Text(
                text = "REFRESH",
                color = colors.accent,
                fontSize = 10.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
                modifier = Modifier.clickable { onRefreshReceived() },
            )
        },
    ) {
        when (installStatus) {
            is InstallStatus.Idle -> Unit
            is InstallStatus.Preparing -> Text("Preparing ${installStatus.label}...", color = colors.textSecondary, fontSize = 12.sp)
            is InstallStatus.Streaming -> Text("Streaming ${installStatus.entry} from ${installStatus.label}...", color = colors.accent, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
            is InstallStatus.PendingUserAction -> Text("Confirm installation prompt for ${installStatus.label}", color = colors.warning, fontSize = 12.sp)
            is InstallStatus.NeedsPermission -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        text = "Allow unknown app installs",
                        color = colors.warning,
                        fontSize = 12.sp,
                        modifier = Modifier.weight(1f),
                    )
                    SecondaryButton(text = "SETTINGS", onClick = onOpenInstallPermission)
                }
            }
            is InstallStatus.Success -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(installStatus.message, color = colors.success, fontSize = 12.sp, modifier = Modifier.weight(1f))
                    Text("DISMISS", color = colors.textMuted, fontSize = 10.sp, modifier = Modifier.clickable { onClearInstallStatus() })
                }
            }
            is InstallStatus.Failed -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(installStatus.message, color = colors.danger, fontSize = 12.sp, modifier = Modifier.weight(1f))
                    Text("DISMISS", color = colors.textMuted, fontSize = 10.sp, modifier = Modifier.clickable { onClearInstallStatus() })
                }
            }
        }

        if (receivedPackages.isEmpty()) {
            Text(
                text = "Received .apk, .apks, and .xapk bundles appear here for streaming PackageInstaller installation.",
                color = colors.textMuted,
                fontSize = 12.sp,
            )
        } else {
            Spacer(Modifier.height(6.dp))
            receivedPackages.forEach { file ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 4.dp),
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
                    Spacer(Modifier.width(8.dp))
                    SecondaryButton(
                        text = "INSTALL",
                        onClick = { onInstallPackage(file.absolutePath) },
                    )
                }
            }
        }
    }
}

@Composable
private fun FileProgressRow(file: FfiFileProgress) {
    val colors = LocalRailPipeColors.current
    val total = file.totalBytes.toDouble().coerceAtLeast(1.0)
    val fraction = (file.transferredBytes.toDouble() / total).toFloat().coerceIn(0f, 1f)
    val statusText = when {
        file.dedupSkipped -> "DEDUP"
        file.verified -> "VERIFIED"
        file.completed -> "DONE"
        else -> "${(fraction * 100).toInt()}%"
    }
    val statusColor = when {
        file.verified || file.dedupSkipped || file.completed -> colors.success
        else -> colors.textSecondary
    }
    val laneColor = if (file.lane == "A") colors.laneA else colors.laneB

    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.weight(1f),
            ) {
                Box(
                    modifier = Modifier
                        .border(BorderStroke(1.dp, laneColor), RoundedCornerShape(2.dp))
                        .padding(horizontal = 5.dp, vertical = 1.dp),
                ) {
                    Text(
                        text = "LANE ${file.lane}",
                        color = laneColor,
                        fontSize = 9.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace,
                    )
                }
                Spacer(Modifier.width(8.dp))
                Text(
                    text = file.relPath,
                    color = colors.textPrimary,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Spacer(Modifier.width(8.dp))
            Text(
                text = statusText,
                color = statusColor,
                fontSize = 10.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
            )
        }
        Spacer(Modifier.height(5.dp))
        LinearProgressIndicator(
            progress = { fraction },
            modifier = Modifier
                .fillMaxWidth()
                .height(4.dp),
            color = if (file.completed || file.verified || file.dedupSkipped) colors.success else colors.accent,
            trackColor = colors.bg,
        )
        Spacer(Modifier.height(3.dp))
        Text(
            text = "${formatBytes(file.transferredBytes.toLong())} / ${formatBytes(file.totalBytes.toLong())}",
            color = colors.textMuted,
            fontSize = 10.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun RectCard(
    title: String,
    trailing: (@Composable () -> Unit)? = null,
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
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = title,
                color = colors.textMuted,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                fontFamily = FontFamily.Monospace,
                letterSpacing = 0.9.sp,
            )
            trailing?.invoke()
        }
        Spacer(Modifier.height(10.dp))
        content()
    }
}

@Composable
private fun MetricTile(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    highlight: Boolean = false,
) {
    val colors = LocalRailPipeColors.current
    Column(
        modifier = modifier
            .background(if (highlight) colors.accentSoft else colors.surfaceAlt, RoundedCornerShape(2.dp))
            .border(BorderStroke(1.dp, if (highlight) colors.accent else colors.border), RoundedCornerShape(2.dp))
            .padding(10.dp),
    ) {
        Text(
            text = label,
            color = colors.textMuted,
            fontSize = 9.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
            letterSpacing = 0.7.sp,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            text = value,
            color = if (highlight) colors.accent else colors.textPrimary,
            fontSize = 17.sp,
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
            .background(if (selected) colors.accentSoft else colors.bg, RoundedCornerShape(2.dp))
            .border(BorderStroke(1.dp, if (selected) colors.accent else colors.border), RoundedCornerShape(2.dp))
            .clickable { onClick() }
            .padding(vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            color = if (selected) colors.accent else colors.textSecondary,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
        )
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
            fontSize = 9.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun NoticeBanner(
    title: String,
    message: String,
    borderColor: Color,
    bgColor: Color,
    textColor: Color,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(bgColor, RoundedCornerShape(2.dp))
            .border(BorderStroke(1.dp, borderColor), RoundedCornerShape(2.dp))
            .padding(horizontal = 12.dp, vertical = 8.dp),
    ) {
        Text(
            text = title,
            color = textColor,
            fontSize = 9.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
        )
        Spacer(Modifier.height(2.dp))
        Text(
            text = message,
            color = textColor,
            fontSize = 11.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun KeyValueRow(key: String, value: String) {
    val colors = LocalRailPipeColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Text(text = key, color = colors.textMuted, fontSize = 11.sp)
        Spacer(Modifier.width(12.dp))
        Text(
            text = value,
            color = colors.textPrimary,
            fontSize = 11.sp,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun CompactTextField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    singleLine: Boolean,
    keyboardType: KeyboardType = KeyboardType.Text,
    modifier: Modifier = Modifier,
) {
    val colors = LocalRailPipeColors.current
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label, fontSize = 11.sp) },
        singleLine = singleLine,
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
        shape = RoundedCornerShape(2.dp),
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = colors.accent,
            unfocusedBorderColor = colors.borderStrong,
            focusedLabelColor = colors.accent,
            unfocusedLabelColor = colors.textMuted,
            focusedTextColor = colors.textPrimary,
            unfocusedTextColor = colors.textPrimary,
            cursorColor = colors.accent,
        ),
        modifier = modifier.fillMaxWidth(),
    )
}

@Composable
private fun PrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = LocalRailPipeColors.current
    Button(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(2.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = colors.accent,
            contentColor = colors.accentText,
            disabledContainerColor = colors.surfaceAlt,
            disabledContentColor = colors.textMuted,
        ),
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
        modifier = modifier,
    ) {
        Text(
            text = text,
            fontSize = 11.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
        )
    }
}

@Composable
private fun SecondaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = LocalRailPipeColors.current
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(2.dp),
        border = BorderStroke(1.dp, if (enabled) colors.borderStrong else colors.border),
        colors = ButtonDefaults.outlinedButtonColors(
            contentColor = colors.textPrimary,
            disabledContentColor = colors.textMuted,
        ),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
        modifier = modifier,
    ) {
        Text(
            text = text,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
        )
    }
}

@Composable
private fun DangerButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalRailPipeColors.current
    OutlinedButton(
        onClick = onClick,
        shape = RoundedCornerShape(2.dp),
        border = BorderStroke(1.dp, colors.danger),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = colors.dangerSoft,
            contentColor = colors.danger,
        ),
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 10.dp),
        modifier = modifier,
    ) {
        Text(
            text = text,
            fontSize = 11.sp,
            fontWeight = FontWeight.Bold,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
        )
    }
}

private fun formatMbs(bytesPerSec: Double): String {
    val mbs = (bytesPerSec / (1024.0 * 1024.0)).coerceAtLeast(0.0)
    return String.format(Locale.US, "%.2f MB/s", mbs)
}

private fun formatBytes(bytes: Long): String {
    if (bytes < 1024L) return "$bytes B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
    val mb = kb / 1024.0
    if (mb < 1024.0) return String.format(Locale.US, "%.2f MB", mb)
    val gb = mb / 1024.0
    return String.format(Locale.US, "%.2f GB", gb)
}
