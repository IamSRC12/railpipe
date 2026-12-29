package app.railpipe.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiNetworkSpecifier
import android.os.Build
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class DirectApClientState(
    val connecting: Boolean = false,
    val connected: Boolean = false,
    val ssid: String? = null,
    val error: String? = null,
)

/**
 * Joins a peer's Direct AP Wi-Fi network from QR pairing credentials on API 29+ using
 * [WifiNetworkSpecifier.Builder] + [ConnectivityManager.requestNetwork].
 */
class DirectApClient(context: Context) {

    private val connectivityManager =
        context.applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager

    private var activeCallback: ConnectivityManager.NetworkCallback? = null
    private var activeNetwork: Network? = null

    private val _state = MutableStateFlow(DirectApClientState())
    val state: StateFlow<DirectApClientState> = _state.asStateFlow()

    val network: Network?
        get() = activeNetwork

    fun connect(
        ssid: String,
        passphrase: String,
        bindProcess: Boolean = true,
        timeoutMs: Int = 25_000,
        onConnected: (Network) -> Unit = {},
        onError: (String) -> Unit = {},
    ) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            val msg = "WifiNetworkSpecifier requires Android 10 (API 29) or newer; join Wi-Fi manually."
            _state.value = DirectApClientState(error = msg)
            onError(msg)
            return
        }
        if (ssid.isBlank()) {
            val msg = "Missing Direct AP SSID"
            _state.value = DirectApClientState(error = msg)
            onError(msg)
            return
        }

        disconnect()
        _state.value = DirectApClientState(connecting = true, ssid = ssid)

        val specifierBuilder = WifiNetworkSpecifier.Builder().setSsid(ssid)
        if (passphrase.isNotEmpty()) {
            specifierBuilder.setWpa2Passphrase(passphrase)
        }

        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .setNetworkSpecifier(specifierBuilder.build())
            .build()

        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                activeNetwork = network
                if (bindProcess) {
                    runCatching { connectivityManager.bindProcessToNetwork(network) }
                }
                _state.value = DirectApClientState(connected = true, ssid = ssid)
                onConnected(network)
            }

            override fun onUnavailable() {
                activeNetwork = null
                val msg = "Direct AP unavailable or user cancelled ($ssid)"
                _state.value = DirectApClientState(error = msg, ssid = ssid)
                onError(msg)
            }

            override fun onLost(network: Network) {
                if (activeNetwork == network) {
                    activeNetwork = null
                    if (bindProcess) {
                        runCatching { connectivityManager.bindProcessToNetwork(null) }
                    }
                    _state.value = DirectApClientState(error = "Lost connection to $ssid")
                }
            }
        }

        activeCallback = callback
        try {
            connectivityManager.requestNetwork(request, callback, timeoutMs)
        } catch (t: Throwable) {
            activeCallback = null
            val msg = "Failed to request Direct AP network: ${t.message}"
            _state.value = DirectApClientState(error = msg, ssid = ssid)
            onError(msg)
        }
    }

    fun disconnect() {
        runCatching { connectivityManager.bindProcessToNetwork(null) }
        activeCallback?.let { cb ->
            runCatching { connectivityManager.unregisterNetworkCallback(cb) }
        }
        activeCallback = null
        activeNetwork = null
        _state.value = DirectApClientState()
    }
}
