package app.railpipe.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.SocketTimeoutException

data class LanPeer(
    val ip: String,
    val port: Int,
    val deviceName: String,
    val deviceOs: String,
    val pipeKind: String,
    val securityMode: String,
    val pairingCode: String?,
)

/**
 * Pure-Kotlin UDP LAN scanner listening on port 47201 (SO_REUSEADDR) for RailPipe host beacons.
 */
object LanDiscoveryClient {
    private const val DISCOVERY_PORT = 47201

    suspend fun scanOnce(timeoutMs: Int = 1800): List<LanPeer> = withContext(Dispatchers.IO) {
        val found = LinkedHashMap<String, LanPeer>()
        var socket: DatagramSocket? = null
        try {
            socket = DatagramSocket(null).apply {
                reuseAddress = true
                bind(InetSocketAddress(DISCOVERY_PORT))
                soTimeout = 350
            }
            val buf = ByteArray(4096)
            val deadline = System.currentTimeMillis() + timeoutMs
            while (System.currentTimeMillis() < deadline) {
                val pkt = DatagramPacket(buf, buf.size)
                try {
                    socket.receive(pkt)
                    val jsonText = String(pkt.data, pkt.offset, pkt.length, Charsets.UTF_8)
                    val obj = JSONObject(jsonText)
                    val ip = pkt.address.hostAddress ?: continue
                    val port = obj.optInt("tcp_port", 47200)
                    val name = obj.optString("device_name", "RailPipe Peer")
                    val os = obj.optString("device_os", "android")
                    val pipeKind = obj.optString("pipe_kind", "Wifi5")
                    val secRaw = obj.optString("security_mode", "SharedLanEncrypted")
                    val secMode = when (secRaw) {
                        "DirectApNoEncrypt" -> "ap_plain"
                        "DirectApEncrypted" -> "ap_enc"
                        else -> "lan_enc"
                    }
                    val hint = obj.optString("session_hint", "")
                    val code = extractCode(hint)
                    found["$ip:$port"] = LanPeer(
                        ip = ip,
                        port = port,
                        deviceName = name,
                        deviceOs = os,
                        pipeKind = pipeKind,
                        securityMode = secMode,
                        pairingCode = code,
                    )
                } catch (_: SocketTimeoutException) {
                    // keep listening until deadline
                } catch (_: Throwable) {
                    // ignore malformed packets
                }
            }
        } catch (_: Throwable) {
            // port unavailable or no Wi-Fi
        } finally {
            runCatching { socket?.close() }
        }
        found.values.toList()
    }

    private fun extractCode(hint: String?): String? {
        if (hint.isNullOrBlank()) return null
        val cleaned = hint.removePrefix("CODE:").filter { it.isDigit() }
        return if (cleaned.length == 6) "${cleaned.substring(0, 3)}-${cleaned.substring(3)}" else null
    }
}
