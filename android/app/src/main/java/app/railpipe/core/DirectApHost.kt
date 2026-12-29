package app.railpipe.core

import android.annotation.SuppressLint
import android.content.Context
import android.net.wifi.p2p.WifiP2pConfig
import android.net.wifi.p2p.WifiP2pGroup
import android.net.wifi.p2p.WifiP2pInfo
import android.net.wifi.p2p.WifiP2pManager
import android.os.Build
import android.os.Looper
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.security.SecureRandom

data class DirectApState(
    val active: Boolean = false,
    val starting: Boolean = false,
    val ssid: String? = null,
    val passphrase: String? = null,
    val bandGhz: String? = null,
    val groupOwnerIp: String = RailPipeBridge.DEFAULT_GO_IP,
    val error: String? = null,
)

/**
 * Manages an Android Wi-Fi Direct Group Owner hotspot ("Direct AP").
 *
 * On API 29+, requests [WifiP2pConfig.GROUP_OWNER_BAND_5GHZ] first for maximum throughput,
 * and automatically falls back to [WifiP2pConfig.GROUP_OWNER_BAND_2GHZ] if 5 GHz group creation
 * fails (e.g., regulatory domain or chipset restriction).
 */
class DirectApHost(context: Context) {

    private val appContext = context.applicationContext
    private val manager: WifiP2pManager? =
        appContext.getSystemService(Context.WIFI_P2P_SERVICE) as? WifiP2pManager
    private var channel: WifiP2pManager.Channel? = null

    private val _state = MutableStateFlow(DirectApState())
    val state: StateFlow<DirectApState> = _state.asStateFlow()

    private fun ensureChannel(): WifiP2pManager.Channel? {
        val mgr = manager ?: return null
        if (channel == null) {
            channel = mgr.initialize(appContext, Looper.getMainLooper()) {
                _state.value = DirectApState(error = "Wi-Fi P2P channel disconnected")
            }
        }
        return channel
    }

    /**
     * Starts a Wi-Fi Direct group preferring 5 GHz with automatic fallback to 2.4 GHz on API 29+.
     */
    @SuppressLint("MissingPermission")
    fun start(onReady: (DirectApState) -> Unit = {}, onError: (String) -> Unit = {}) {
        val mgr = manager
        val ch = ensureChannel()
        if (mgr == null || ch == null) {
            val msg = "Wi-Fi Direct is unavailable on this device"
            _state.value = DirectApState(error = msg)
            onError(msg)
            return
        }

        _state.value = DirectApState(starting = true)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val ssid = generateDirectSsid()
            val passphrase = generatePassphrase()
            createGroupWithBand(
                mgr = mgr,
                ch = ch,
                ssid = ssid,
                passphrase = passphrase,
                band = WifiP2pConfig.GROUP_OWNER_BAND_5GHZ,
                onSuccess = {
                    fetchGroupDetails(mgr, ch, fallbackBand = "5", onReady = onReady)
                },
                onFailure = { reason5 ->
                    // Automatic fallback from 5 GHz to 2.4 GHz
                    createGroupWithBand(
                        mgr = mgr,
                        ch = ch,
                        ssid = ssid,
                        passphrase = passphrase,
                        band = WifiP2pConfig.GROUP_OWNER_BAND_2GHZ,
                        onSuccess = {
                            fetchGroupDetails(mgr, ch, fallbackBand = "2.4", onReady = onReady)
                        },
                        onFailure = { reason24 ->
                            val msg = "Direct AP failed (5GHz=$reason5, 2.4GHz=$reason24)"
                            _state.value = DirectApState(error = msg)
                            onError(msg)
                        },
                    )
                },
            )
        } else {
            mgr.createGroup(ch, object : WifiP2pManager.ActionListener {
                override fun onSuccess() {
                    fetchGroupDetails(mgr, ch, fallbackBand = "2.4", onReady = onReady)
                }

                override fun onFailure(reason: Int) {
                    val msg = "Direct AP failed: ${p2pReasonToText(reason)}"
                    _state.value = DirectApState(error = msg)
                    onError(msg)
                }
            })
        }
    }

    @SuppressLint("MissingPermission")
    private fun createGroupWithBand(
        mgr: WifiP2pManager,
        ch: WifiP2pManager.Channel,
        ssid: String,
        passphrase: String,
        band: Int,
        onSuccess: () -> Unit,
        onFailure: (String) -> Unit,
    ) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            onFailure("API < 29")
            return
        }
        val config = try {
            WifiP2pConfig.Builder()
                .setNetworkName(ssid)
                .setPassphrase(passphrase)
                .enablePersistentMode(false)
                .setGroupOperatingBand(band)
                .build()
        } catch (t: Throwable) {
            onFailure(t.message ?: "invalid P2P config")
            return
        }

        mgr.createGroup(ch, config, object : WifiP2pManager.ActionListener {
            override fun onSuccess() = onSuccess()
            override fun onFailure(reason: Int) = onFailure(p2pReasonToText(reason))
        })
    }

    @SuppressLint("MissingPermission")
    private fun fetchGroupDetails(
        mgr: WifiP2pManager,
        ch: WifiP2pManager.Channel,
        fallbackBand: String,
        onReady: (DirectApState) -> Unit,
    ) {
        mgr.requestGroupInfo(ch) { group: WifiP2pGroup? ->
            mgr.requestConnectionInfo(ch) { info: WifiP2pInfo? ->
                val bandStr = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && group != null) {
                    when {
                        group.frequency >= 5000 -> "5"
                        group.frequency >= 2400 -> "2.4"
                        else -> fallbackBand
                    }
                } else {
                    fallbackBand
                }
                val goIp = info?.groupOwnerAddress?.hostAddress ?: RailPipeBridge.DEFAULT_GO_IP
                val ready = DirectApState(
                    active = true,
                    starting = false,
                    ssid = group?.networkName,
                    passphrase = group?.passphrase,
                    bandGhz = bandStr,
                    groupOwnerIp = goIp,
                    error = null,
                )
                _state.value = ready
                onReady(ready)
            }
        }
    }

    @SuppressLint("MissingPermission")
    fun stop(onDone: () -> Unit = {}) {
        val mgr = manager
        val ch = channel
        if (mgr == null || ch == null) {
            _state.value = DirectApState()
            onDone()
            return
        }
        mgr.removeGroup(ch, object : WifiP2pManager.ActionListener {
            override fun onSuccess() {
                _state.value = DirectApState()
                onDone()
            }

            override fun onFailure(reason: Int) {
                _state.value = DirectApState()
                onDone()
            }
        })
    }

    private fun generateDirectSsid(): String {
        val alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
        val rnd = SecureRandom()
        val suffix = buildString(4) {
            repeat(4) { append(alphabet[rnd.nextInt(alphabet.length)]) }
        }
        return "DIRECT-RP-$suffix"
    }

    private fun generatePassphrase(): String {
        val alphabet = "abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789"
        val rnd = SecureRandom()
        return buildString(14) {
            repeat(14) { append(alphabet[rnd.nextInt(alphabet.length)]) }
        }
    }

    private fun p2pReasonToText(reason: Int): String = when (reason) {
        WifiP2pManager.ERROR -> "ERROR"
        WifiP2pManager.P2P_UNSUPPORTED -> "P2P_UNSUPPORTED"
        WifiP2pManager.BUSY -> "BUSY"
        WifiP2pManager.NO_SERVICE_REQUESTS -> "NO_SERVICE_REQUESTS"
        else -> "CODE_$reason"
    }
}
