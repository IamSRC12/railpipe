package app.railpipe

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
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
import app.railpipe.core.AndroidSpeedTestResult
import app.railpipe.core.ApkInstaller
import app.railpipe.core.DirectApClient
import app.railpipe.core.DirectApHost
import app.railpipe.core.LanDiscoveryClient
import app.railpipe.core.LanPeer
import app.railpipe.core.PickedFile
import app.railpipe.core.RailPipeBridge
import app.railpipe.core.SpeedTestClient
import app.railpipe.core.TransferService
import app.railpipe.ui.RailPipeScreen
import app.railpipe.ui.RailPipeTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

class MainActivity : ComponentActivity() {

    private lateinit var directApHost: DirectApHost
    private lateinit var directApClient: DirectApClient
    private lateinit var receivedDir: File

    private val pickedFilesState = mutableStateOf<List<PickedFile>>(emptyList())
    private val receivedPackagesState = mutableStateOf<List<File>>(emptyList())
    private val isSendingState = mutableStateOf(false)
    private val encryptDirectApState = mutableStateOf(false)
    private val lanPeersState = mutableStateOf<List<LanPeer>>(emptyList())
    private val scanningPeersState = mutableStateOf(false)
    private val speedTestingState = mutableStateOf(false)
    private val speedResultState = mutableStateOf<AndroidSpeedTestResult?>(null)
    private val speedErrorState = mutableStateOf<String?>(null)
    private val autoConnectDevicesState = mutableStateOf<Set<String>>(emptySet())
    private val wifiBandState = mutableStateOf("2.4")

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
    ) { }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        directApHost = DirectApHost(this)
        directApClient = DirectApClient(this)
        receivedDir = File(getExternalFilesDir(null) ?: filesDir, "received").apply { mkdirs() }
        autoConnectDevicesState.value = loadAutoConnectDevices()
        wifiBandState.value = RailPipeBridge.detectWifiBandGhz(this)
        refreshReceivedPackages()
        requestRuntimePermissions()

        setContent {
            // Default to warm organic paper light theme matching the RailPipe design
            var darkTheme by remember { mutableStateOf(false) }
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
            val lanPeers by lanPeersState
            val scanningPeers by scanningPeersState
            val speedTesting by speedTestingState
            val speedResult by speedResultState
            val speedError by speedErrorState
            val autoConnectDevices by autoConnectDevicesState
            val wifiBand by wifiBandState

            LaunchedEffect(Unit) {
                RailPipeBridge.getOrInitEngine()
                // Auto-start Receive on LAN so the 6-digit PIN is immediately visible on open
                if (!RailPipeBridge.isHosting.value) {
                    val band = RailPipeBridge.detectWifiBandGhz(this@MainActivity)
                    wifiBandState.value = band
                    val lanIp = withContext(Dispatchers.IO) { RailPipeBridge.getLocalLanIp() }
                    TransferService.start(this@MainActivity, "Ready on Wi-Fi ($band GHz) & USB")
                    RailPipeBridge.startHost(
                        destDir = receivedDir,
                        hostIp = lanIp,
                        bindPort = RailPipeBridge.DEFAULT_TCP_PORT,
                        directAp = false,
                        encryptDirectAp = false,
                        bandGhz = band,
                    )
                }
                while (true) {
                    wifiBandState.value = RailPipeBridge.detectWifiBandGhz(this@MainActivity)
                    if (!isSendingState.value) {
                        val found = LanDiscoveryClient.scanOnce(1500)
                        lanPeersState.value = found
                    }
                    delay(3500)
                }
            }

            RailPipeTheme(darkTheme = darkTheme) {
                RailPipeScreen(
                    darkTheme = darkTheme,
                    onToggleTheme = { darkTheme = !darkTheme },
                    isHosting = isHosting,
                    wifiBandGhz = directApState.bandGhz ?: wifiBand,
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
                    lanPeers = lanPeers,
                    scanningPeers = scanningPeers,
                    autoConnectDevices = autoConnectDevices,
                    speedTesting = speedTesting,
                    speedResult = speedResult,
                    speedError = speedError,
                    onToggleAutoConnect = { deviceName ->
                        val next = autoConnectDevicesState.value.toMutableSet()
                        if (!next.add(deviceName)) next.remove(deviceName)
                        autoConnectDevicesState.value = next
                        saveAutoConnectDevices(next)
                    },
                    onScanPeers = {
                        scope.launch {
                            scanningPeersState.value = true
                            try {
                                lanPeersState.value = LanDiscoveryClient.scanOnce(2000)
                            } finally {
                                scanningPeersState.value = false
                            }
                        }
                    },
                    onRunSpeedTest = { hostIp, port ->
                        scope.launch {
                            speedTestingState.value = true
                            speedResultState.value = null
                            speedErrorState.value = null
                            try {
                                val res = SpeedTestClient.run(hostIp, port, durationMs = 2500L)
                                res.onSuccess { speedResultState.value = it }
                                    .onFailure { speedErrorState.value = it.message ?: "Speed test failed" }
                            } finally {
                                speedTestingState.value = false
                            }
                        }
                    },
                    onEncryptDirectApChange = { encryptDirectApState.value = it },
                    onStartHostLan = {
                        val band = RailPipeBridge.detectWifiBandGhz(this@MainActivity)
                        wifiBandState.value = band
                        TransferService.start(this@MainActivity, "Ready on Wi-Fi ($band GHz) & USB")
                        scope.launch {
                            val lanIp = withContext(Dispatchers.IO) { RailPipeBridge.getLocalLanIp() }
                            RailPipeBridge.startHost(
                                destDir = receivedDir,
                                hostIp = lanIp,
                                bindPort = RailPipeBridge.DEFAULT_TCP_PORT,
                                directAp = false,
                                encryptDirectAp = false,
                                bandGhz = band,
                            )
                            refreshReceivedPackages()
                        }
                    },
                    onStartHostWithDirectAp = {
                        TransferService.start(this@MainActivity, "Hosting Direct 5 GHz AP")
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

    private fun loadAutoConnectDevices(): Set<String> {
        val prefs = getSharedPreferences("railpipe_prefs", Context.MODE_PRIVATE)
        return prefs.getStringSet("auto_connect_devices", emptySet())?.toSet() ?: emptySet()
    }

    private fun saveAutoConnectDevices(set: Set<String>) {
        val prefs = getSharedPreferences("railpipe_prefs", Context.MODE_PRIVATE)
        prefs.edit().putStringSet("auto_connect_devices", set).apply()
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
