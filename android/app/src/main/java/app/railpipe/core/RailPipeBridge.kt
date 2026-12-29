package app.railpipe.core

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import uniffi.railpipe_ffi.FfiApkBundleInfo
import uniffi.railpipe_ffi.FfiFileInput
import uniffi.railpipe_ffi.FfiPairingInfo
import uniffi.railpipe_ffi.FfiProgressListener
import uniffi.railpipe_ffi.FfiSessionOutcome
import uniffi.railpipe_ffi.FfiTelemetrySnapshot
import uniffi.railpipe_ffi.RailPipeEngine
import java.io.File
import java.util.concurrent.atomic.AtomicLong

/**
 * Lightweight metadata for a user-picked SAF document URI before its FD is detached for send.
 */
data class PickedFile(
    val uri: Uri,
    val displayName: String,
    val sizeBytes: Long,
    val modifiedMs: Long,
)

/**
 * Zero-copy Kotlin wrapper over the frozen UniFFI [RailPipeEngine].
 *
 * Strictly enforces the zero-copy contract:
 * - Picked content URIs are opened via [android.content.ContentResolver.openFileDescriptor],
 *   detached via [ParcelFileDescriptor.detachFd], and passed exclusively as integer `rawFd`
 *   in [FfiFileInput] (file bytes are never copied into Kotlin ByteArrays).
 * - Implements [FfiProgressListener] updating [telemetry] at <= 10 Hz (100 ms interval).
 */
object RailPipeBridge : FfiProgressListener {

    const val DEFAULT_TCP_PORT: UShort = 47200u
    const val DEFAULT_GO_IP: String = "192.168.49.1"
    private const val TELEMETRY_MIN_INTERVAL_MS = 100L

    @Volatile
    private var engineInstance: RailPipeEngine? = null
    private val engineLock = Any()

    private val lastEmitElapsedMs = AtomicLong(0L)

    private val _nativeAvailable = MutableStateFlow(false)
    val nativeAvailable: StateFlow<Boolean> = _nativeAvailable.asStateFlow()

    private val _nativeError = MutableStateFlow<String?>(null)
    val nativeError: StateFlow<String?> = _nativeError.asStateFlow()

    private val _telemetry = MutableStateFlow<FfiTelemetrySnapshot?>(null)
    val telemetry: StateFlow<FfiTelemetrySnapshot?> = _telemetry.asStateFlow()

    private val _pairingInfo = MutableStateFlow<FfiPairingInfo?>(null)
    val pairingInfo: StateFlow<FfiPairingInfo?> = _pairingInfo.asStateFlow()

    private val _isHosting = MutableStateFlow(false)
    val isHosting: StateFlow<Boolean> = _isHosting.asStateFlow()

    private val _lastOutcome = MutableStateFlow<FfiSessionOutcome?>(null)
    val lastOutcome: StateFlow<FfiSessionOutcome?> = _lastOutcome.asStateFlow()

    private val _statusMessage = MutableStateFlow<String?>(null)
    val statusMessage: StateFlow<String?> = _statusMessage.asStateFlow()

    /**
     * Lazily constructs the native Rust [RailPipeEngine]. If `librailpipe_ffi.so` is not yet
     * packaged for this ABI, records a clear status message instead of crashing the app.
     */
    fun getOrInitEngine(): RailPipeEngine? {
        engineInstance?.let { return it }
        synchronized(engineLock) {
            engineInstance?.let { return it }
            val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim().ifEmpty { "Android" }
            return try {
                RailPipeEngine(deviceName).also {
                    engineInstance = it
                    _nativeAvailable.value = true
                    _nativeError.value = null
                }
            } catch (t: Throwable) {
                val msg = "Native library librailpipe_ffi.so unavailable: ${t.message ?: t::class.simpleName}"
                _nativeAvailable.value = false
                _nativeError.value = msg
                _statusMessage.value = msg
                null
            }
        }
    }

    override fun onTelemetry(snapshot: FfiTelemetrySnapshot) {
        val now = SystemClock.elapsedRealtime()
        val isTerminal = snapshot.state == "Completed" ||
            snapshot.state == "Failed" ||
            snapshot.state == "Cancelled"
        val prev = lastEmitElapsedMs.get()
        if (isTerminal || (now - prev) >= TELEMETRY_MIN_INTERVAL_MS) {
            lastEmitElapsedMs.set(now)
            _telemetry.value = snapshot
        }
    }

    /**
     * Query lightweight display metadata (name, size, mtime) from a SAF URI without reading bytes.
     */
    fun resolvePickedFile(context: Context, uri: Uri): PickedFile {
        var displayName = uri.lastPathSegment?.substringAfterLast('/') ?: "file"
        var sizeBytes = -1L
        var modifiedMs = 0L

        val projection = arrayOf(
            OpenableColumns.DISPLAY_NAME,
            OpenableColumns.SIZE,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
        )
        runCatching {
            context.contentResolver.query(uri, projection, null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (nameIdx >= 0 && !cursor.isNull(nameIdx)) {
                        displayName = cursor.getString(nameIdx)
                    }
                    val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
                    if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) {
                        sizeBytes = cursor.getLong(sizeIdx)
                    }
                    val modIdx = cursor.getColumnIndex(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                    if (modIdx >= 0 && !cursor.isNull(modIdx)) {
                        modifiedMs = cursor.getLong(modIdx)
                    }
                }
            }
        }

        if (sizeBytes < 0L) {
            runCatching {
                context.contentResolver.openFileDescriptor(uri, "r")?.use { pfd ->
                    if (pfd.statSize >= 0L) {
                        sizeBytes = pfd.statSize
                    }
                }
            }
        }

        return PickedFile(
            uri = uri,
            displayName = sanitizeRelPath(displayName),
            sizeBytes = sizeBytes.coerceAtLeast(0L),
            modifiedMs = modifiedMs,
        )
    }

    /**
     * Starts the Android TCP listener host (zero-firewall-popup direction rule).
     */
    suspend fun startHost(
        destDir: File,
        hostIp: String = DEFAULT_GO_IP,
        bindPort: UShort = DEFAULT_TCP_PORT,
        directAp: Boolean = true,
        encryptDirectAp: Boolean = false,
        ssid: String? = null,
        passphrase: String? = null,
        bandGhz: String? = null,
    ): Result<FfiPairingInfo> = withContext(Dispatchers.IO) {
        val engine = getOrInitEngine()
            ?: return@withContext Result.failure(IllegalStateException(_nativeError.value ?: "Engine unavailable"))

        destDir.mkdirs()
        runCatching {
            val info = engine.startHost(
                bindPort = bindPort,
                destDir = destDir.absolutePath,
                hostIp = hostIp,
                directAp = directAp,
                encryptDirectAp = encryptDirectAp,
                ssid = ssid,
                passphrase = passphrase,
                bandGhz = bandGhz,
            )
            _pairingInfo.value = info
            _isHosting.value = true
            _statusMessage.value = "Hosting on ${info.hostIp}:${info.port}"
            info
        }.onFailure { e ->
            _isHosting.value = false
            _statusMessage.value = "Host failed: ${e.message}"
        }
    }

    suspend fun stopHost() = withContext(Dispatchers.IO) {
        runCatching { engineInstance?.stopHost() }
        _isHosting.value = false
        _pairingInfo.value = null
        _statusMessage.value = "Host stopped"
    }

    /**
     * Connects outbound to a peer host and transfers [pickedFiles] via detached RawFds (zero-copy).
     *
     * File ownership of each detached integer FD transfers directly to Rust (`File::from_raw_fd`).
     * If preparing inputs fails before reaching Rust, already-detached FDs are adopted and closed.
     */
    suspend fun connectAndSend(
        context: Context,
        hostIp: String,
        port: UShort,
        pickedFiles: List<PickedFile>,
        securityMode: String,
        qrSecretHex: String?,
        secondaryAdbPort: UShort?,
    ): Result<FfiSessionOutcome> = withContext(Dispatchers.IO) {
        val engine = getOrInitEngine()
            ?: return@withContext Result.failure(IllegalStateException(_nativeError.value ?: "Engine unavailable"))

        if (pickedFiles.isEmpty()) {
            return@withContext Result.failure(IllegalArgumentException("No files selected"))
        }

        val inputs = mutableListOf<FfiFileInput>()
        val detachedFds = mutableListOf<Int>()
        var handedOffToRust = false

        try {
            for (item in pickedFiles) {
                val pfd = context.contentResolver.openFileDescriptor(item.uri, "r")
                    ?: throw IllegalStateException("Cannot open file descriptor for ${item.displayName}")
                val size = if (item.sizeBytes > 0L) {
                    item.sizeBytes.toULong()
                } else {
                    pfd.statSize.coerceAtLeast(0L).toULong()
                }
                // Zero-copy handoff: detach raw Unix fd and pass ONLY the Int to Rust.
                val rawFd = pfd.detachFd()
                detachedFds.add(rawFd)
                inputs.add(
                    FfiFileInput(
                        relPath = item.displayName,
                        path = null,
                        rawFd = rawFd,
                        size = size,
                        modifiedMs = item.modifiedMs,
                    )
                )
            }

            _statusMessage.value = "Connecting to $hostIp:$port..."
            _lastOutcome.value = null
            lastEmitElapsedMs.set(0L)

            handedOffToRust = true
            val outcome = engine.connectAndSend(
                hostIp = hostIp.trim(),
                port = port,
                files = inputs,
                securityMode = securityMode,
                qrSecretHex = qrSecretHex?.takeIf { it.isNotBlank() },
                secondaryAdbPort = secondaryAdbPort,
                listener = this@RailPipeBridge,
            )
            _lastOutcome.value = outcome
            // Pull final snapshot directly to guarantee UI shows terminal state
            runCatching { _telemetry.value = engine.getTelemetry() }
            _statusMessage.value = "Sent ${outcome.totalFiles} file(s) in ${outcome.elapsedMs} ms"
            Result.success(outcome)
        } catch (t: Throwable) {
            if (!handedOffToRust) {
                detachedFds.forEach { fd ->
                    runCatching { ParcelFileDescriptor.adoptFd(fd).close() }
                }
            }
            _statusMessage.value = "Transfer failed: ${t.message}"
            Result.failure(t)
        }
    }

    /**
     * Hot-plugs an additional TCP pipe (e.g., USB ADB forward or secondary Wi-Fi) mid-transfer.
     */
    suspend fun attachPipeTcp(
        hostIp: String,
        port: UShort,
        pipeKind: String = "usb_adb",
        label: String = "usb-adb-hotplug",
    ): Result<ULong> = withContext(Dispatchers.IO) {
        val engine = getOrInitEngine()
            ?: return@withContext Result.failure(IllegalStateException(_nativeError.value ?: "Engine unavailable"))
        runCatching {
            val pipeId = engine.attachPipeTcp(hostIp.trim(), port, pipeKind, label)
            _statusMessage.value = "Attached pipe #$pipeId ($label)"
            pipeId
        }.onFailure { e ->
            _statusMessage.value = "Pipe attach failed: ${e.message}"
        }
    }

    fun pause() {
        runCatching { engineInstance?.pause() }
        _statusMessage.value = "Paused — resume state flushed"
    }

    fun resume() {
        runCatching { engineInstance?.resume() }
        _statusMessage.value = "Resumed"
    }

    fun cancel() {
        runCatching { engineInstance?.cancel() }
        _statusMessage.value = "Cancelled — resume state flushed"
    }

    /**
     * Atomically flushes all `.part.meta` sidecar files.
     * Invoked synchronously from Android 15+ [TransferService.onTimeout].
     */
    fun flushResumeState() {
        runCatching { engineInstance?.flushResumeState() }
    }

    fun parsePairingQr(uri: String): Result<FfiPairingInfo> {
        val engine = getOrInitEngine()
        return if (engine != null) {
            runCatching { engine.parsePairingQr(uri.trim()) }
        } else {
            parsePairingQrFallback(uri.trim())
        }
    }

    fun getPairingQr(): String? = runCatching { engineInstance?.getPairingQr() }.getOrNull()

    fun inspectApkBundle(path: String): Result<FfiApkBundleInfo> {
        val engine = getOrInitEngine()
            ?: return Result.failure(IllegalStateException(_nativeError.value ?: "Engine unavailable"))
        return runCatching { engine.inspectApkBundle(path) }
    }

    /**
     * Pure-Kotlin fallback parser matching `railpipe://pair?...` so users can inspect QR URIs
     * even before `librailpipe_ffi.so` is loaded for an emulator ABI.
     */
    private fun parsePairingQrFallback(raw: String): Result<FfiPairingInfo> = runCatching {
        val parsed = Uri.parse(raw)
        require(parsed.scheme == "railpipe" && parsed.host == "pair") {
            "Expected railpipe://pair?... URI"
        }
        val ip = parsed.getQueryParameter("host")
            ?: parsed.getQueryParameter("ip")
            ?: error("Missing host parameter")
        val port = (parsed.getQueryParameter("port")?.toUShortOrNull()) ?: DEFAULT_TCP_PORT
        val sid = parsed.getQueryParameter("sid").orEmpty()
        val secret = parsed.getQueryParameter("sec")
            ?: parsed.getQueryParameter("key")
            ?: parsed.getQueryParameter("secret")
            .orEmpty()
        val mode = parsed.getQueryParameter("mode") ?: "ap_plain"
        FfiPairingInfo(
            sessionIdHex = sid,
            secretHex = secret,
            hostIp = ip,
            port = port,
            ssid = parsed.getQueryParameter("ssid"),
            passphrase = parsed.getQueryParameter("pw")
                ?: parsed.getQueryParameter("psk")
                ?: parsed.getQueryParameter("pass"),
            bandGhz = parsed.getQueryParameter("band"),
            securityMode = mode,
            deviceName = parsed.getQueryParameter("name") ?: "RailPipe Peer",
            qrUri = raw,
        )
    }

    private fun sanitizeRelPath(name: String): String {
        val clean = name.replace('\\', '/').trimStart('/')
        return clean.split('/')
            .filter { it.isNotEmpty() && it != "." && it != ".." }
            .joinToString("/")
            .ifEmpty { "file" }
    }


    /**
     * Deterministic 6-digit pairing code ("XXX-XXX") matching Rust `pairing_code_from_session_hex`.
     */
    fun pairingCodeFromSessionHex(sessionIdHex: String): String {
        val clean = sessionIdHex.trim()
        val value: Long = if (clean.length >= 8) {
            runCatching { clean.substring(0, 8).toLong(16) }.getOrElse { 0L }
        } else {
            var h = 2166136261L
            for (b in clean.toByteArray(Charsets.UTF_8)) {
                h = (h xor (b.toLong() and 0xFFL))
                h = (h * 16777619L) and 0xFFFFFFFFL
            }
            h
        }
        val code = (value % 1_000_000L).toInt()
        return String.format(java.util.Locale.US, "%03d-%03d", code / 1000, code % 1000)
    }

    /**
     * Best-effort local IPv4 address for LAN Receive mode (falls back to Direct AP 192.168.49.1).
     */
    /**
     * Detect the actual Wi-Fi band ("5", "6", or "2.4") from Android's active Wi-Fi link
     * so Windows/peers never mislabel a 2.4 GHz link as 5 GHz.
     */
    @Suppress("DEPRECATION")
    fun detectWifiBandGhz(context: Context): String {
        return runCatching {
            val wm = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? android.net.wifi.WifiManager
            val freq = wm?.connectionInfo?.frequency ?: 0
            when {
                freq >= 5900 -> "6"
                freq >= 4900 -> "5"
                freq in 2400..2500 -> "2.4"
                else -> "2.4"
            }
        }.getOrDefault("2.4")
    }

    fun getLocalLanIp(): String {
        return runCatching {
            val ifaces = java.net.NetworkInterface.getNetworkInterfaces()
            while (ifaces.hasMoreElements()) {
                val iface = ifaces.nextElement()
                if (!iface.isUp || iface.isLoopback) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    val addr = addrs.nextElement()
                    if (addr is java.net.Inet4Address && !addr.isLoopbackAddress) {
                        val ip = addr.hostAddress
                        if (!ip.isNullOrBlank()) return@runCatching ip
                    }
                }
            }
            DEFAULT_GO_IP
        }.getOrDefault(DEFAULT_GO_IP)
    }

    fun shutdown() {
        synchronized(engineLock) {
            runCatching {
                engineInstance?.stopHost()
                engineInstance?.flushResumeState()
                engineInstance?.destroy()
            }
            engineInstance = null
            _isHosting.value = false
        }
    }
}
