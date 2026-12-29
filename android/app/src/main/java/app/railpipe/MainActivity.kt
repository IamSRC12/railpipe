package app.railpipe

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.core.content.ContextCompat
import app.railpipe.core.ApkInstaller
import app.railpipe.core.DirectApClient
import app.railpipe.core.DirectApHost
import app.railpipe.core.PickedFile
import app.railpipe.core.RailPipeBridge
import app.railpipe.core.TransferService
import app.railpipe.ui.RailPipeScreen
import app.railpipe.ui.RailPipeTheme
import kotlinx.coroutines.launch
import java.io.File

class MainActivity : ComponentActivity() {

    private lateinit var directApHost: DirectApHost
    private lateinit var directApClient: DirectApClient
    private lateinit var receivedDir: File

    private val pickedFilesState = mutableStateOf<List<PickedFile>>(emptyList())
    private val receivedPackagesState = mutableStateOf<List<File>>(emptyList())
    private val isSendingState = mutableStateOf(false)
    private val encryptDirectApState = mutableStateOf(false)

    private val openFilesLauncher = registerForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        if (uris.isNotEmpty()) {
            val resolved = uris.map { RailPipeBridge.resolvePickedFile(this, it) }
            pickedFilesState.value = resolved
        }
    }

    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions(),
    ) { /* Permissions are re-checked before invoking Direct AP / notifications */ }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        directApHost = DirectApHost(this)
        directApClient = DirectApClient(this)
        receivedDir = File(getExternalFilesDir(null) ?: filesDir, "received").apply { mkdirs() }
        refreshReceivedPackages()

        requestRuntimePermissions()

        setContent {
            val systemDark = isSystemInDarkTheme()
            var darkTheme by remember { mutableStateOf(systemDark) }
            val scope = rememberCoroutineScope()

            val isHosting by RailPipeBridge.isHosting.collectAsState()
            val directApState by directApHost.state.collectAsState()
            val clientApState by directApClient.state.collectAsState()
            val pairingInfo by RailPipeBridge.pairingInfo.collectAsState()
            val telemetry by RailPipeBridge.telemetry.collectAsState()
            val lastOutcome by RailPipeBridge.lastOutcome.collectAsState()
            val statusMessage by RailPipeBridge.statusMessage.collectAsState()
            val nativeError by RailPipeBridge.nativeError.collectAsState()
            val installStatus by ApkInstaller.status.collectAsState()

            val pickedFiles by pickedFilesState
            val receivedPackages by receivedPackagesState
            val isSending by isSendingState
            val encryptDirectAp by encryptDirectApState

            LaunchedEffect(Unit) {
                // Attempt lazy init once so UI immediately reflects native library availability
                RailPipeBridge.getOrInitEngine()
            }

            RailPipeTheme(darkTheme = darkTheme) {
                RailPipeScreen(
                    darkTheme = darkTheme,
                    onToggleTheme = { darkTheme = !darkTheme },
                    isHosting = isHosting,
                    directApState = directApState,
                    clientApState = clientApState,
                    pairingInfo = pairingInfo,
                    telemetry = telemetry,
                    lastOutcome = lastOutcome,
                    statusMessage = statusMessage,
                    nativeError = nativeError,
                    installStatus = installStatus,
                    pickedFiles = pickedFiles,
                    receivedPackages = receivedPackages,
                    isSending = isSending,
                    encryptDirectAp = encryptDirectAp,
                    onEncryptDirectApChange = { encryptDirectApState.value = it },
                    onStartHostWithDirectAp = {
                        TransferService.start(this@MainActivity, "Hosting Direct AP on port 47200")
                        directApHost.start(
                            onReady = { ap ->
                                scope.launch {
                                    RailPipeBridge.startHost(
                                        destDir = receivedDir,
                                        hostIp = ap.groupOwnerIp,
                                        bindPort = RailPipeBridge.DEFAULT_TCP_PORT,
                                        directAp = true,
                                        encryptDirectAp = encryptDirectApState.value,
                                        ssid = ap.ssid,
                                        passphrase = ap.passphrase,
                                        bandGhz = ap.bandGhz,
                                    )
                                    refreshReceivedPackages()
                                }
                            },
                            onError = {
                                TransferService.stop(this@MainActivity)
                            },
                        )
                    },
                    onStartHostTcpOnly = {
                        TransferService.start(this@MainActivity, "Listening on TCP 47200")
                        scope.launch {
                            RailPipeBridge.startHost(
                                destDir = receivedDir,
                                hostIp = RailPipeBridge.DEFAULT_GO_IP,
                                bindPort = RailPipeBridge.DEFAULT_TCP_PORT,
                                directAp = true,
                                encryptDirectAp = encryptDirectApState.value,
                            )
                            refreshReceivedPackages()
                        }
                    },
                    onStopHost = {
                        scope.launch {
                            RailPipeBridge.stopHost()
                            directApHost.stop()
                            TransferService.stop(this@MainActivity)
                            refreshReceivedPackages()
                        }
                    },
                    onPickFiles = {
                        openFilesLauncher.launch(arrayOf("*/*"))
                    },
                    onClearFiles = {
                        pickedFilesState.value = emptyList()
                    },
                    onParseQr = { uri ->
                        RailPipeBridge.parsePairingQr(uri).getOrNull()
                    },
                    onJoinDirectAp = { ssid, passphrase ->
                        directApClient.connect(ssid = ssid, passphrase = passphrase)
                    },
                    onDisconnectDirectAp = {
                        directApClient.disconnect()
                    },
                    onSendFiles = { form ->
                        val port = form.port.toUShortOrNull() ?: RailPipeBridge.DEFAULT_TCP_PORT
                        val adbPort = form.adbPort.toUShortOrNull()
                        val files = pickedFilesState.value
                        if (files.isEmpty()) return@RailPipeScreen

                        isSendingState.value = true
                        TransferService.start(this@MainActivity, "Sending ${files.size} file(s)")
                        scope.launch {
                            try {
                                RailPipeBridge.connectAndSend(
                                    context = this@MainActivity,
                                    hostIp = form.hostIp,
                                    port = port,
                                    pickedFiles = files,
                                    securityMode = form.securityMode,
                                    qrSecretHex = form.qrSecretHex.takeIf { it.isNotBlank() },
                                    secondaryAdbPort = adbPort,
                                )
                            } finally {
                                isSendingState.value = false
                                if (!RailPipeBridge.isHosting.value) {
                                    TransferService.stop(this@MainActivity)
                                }
                            }
                        }
                    },
                    onAttachUsbPipe = { hostIp, port ->
                        scope.launch {
                            RailPipeBridge.attachPipeTcp(hostIp, port, pipeKind = "usb_adb", label = "usb-adb-hotplug")
                        }
                    },
                    onPause = { RailPipeBridge.pause() },
                    onResume = { RailPipeBridge.resume() },
                    onCancel = { RailPipeBridge.cancel() },
                    onInstallPackage = { path ->
                        scope.launch {
                            ApkInstaller.installFromPath(this@MainActivity, path)
                        }
                    },
                    onOpenInstallPermission = {
                        runCatching { startActivity(ApkInstaller.createInstallPermissionIntent(this@MainActivity)) }
                    },
                    onRefreshReceived = { refreshReceivedPackages() },
                    onClearInstallStatus = { ApkInstaller.clearStatus() },
                    modifier = Modifier.safeDrawingPadding(),
                )
            }
        }
    }

    private fun refreshReceivedPackages() {
        val packages = receivedDir.listFiles()
            ?.filter { it.isFile && ApkInstaller.isSupportedPackage(it.name) }
            ?.sortedByDescending { it.lastModified() }
            ?: emptyList()
        receivedPackagesState.value = packages
    }

    private fun requestRuntimePermissions() {
        val needed = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                add(Manifest.permission.NEARBY_WIFI_DEVICES)
                add(Manifest.permission.POST_NOTIFICATIONS)
            } else {
                add(Manifest.permission.ACCESS_FINE_LOCATION)
            }
        }.filter {
            ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED
        }
        if (needed.isNotEmpty()) {
            permissionLauncher.launch(needed.toTypedArray())
        }
    }

    override fun onDestroy() {
        if (!isChangingConfigurations) {
            directApClient.disconnect()
            directApHost.stop()
        }
        super.onDestroy()
    }
}
