package app.railpipe.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.ByteOrder

data class AndroidSpeedTestResult(
    val mbPerSec: Double,
    val elapsedMs: Long,
    val bytesTransferred: Long,
    val est1GbSec: Double,
    val est5GbSec: Double,
    val est10GbSec: Double,
    val linkSummary: String,
    val tip: String,
)

/**
 * Pure-Kotlin RPIP Speed Test probe speaking exact 34-byte RPIP frames (MsgType 0x14/0x15/0x16)
 * so Android-to-Android users can test link speed directly before transferring multi-GB videos.
 */
object SpeedTestClient {
    private val MAGIC = byteArrayOf('R'.code.toByte(), 'P'.code.toByte(), 'I'.code.toByte(), 'P'.code.toByte())
    private const val MSG_SPEED_START: Byte = 0x14
    private const val MSG_SPEED_CHUNK: Byte = 0x15
    private const val MSG_SPEED_RESULT: Byte = 0x16

    suspend fun run(
        hostIp: String,
        port: Int,
        durationMs: Long = 2500L,
    ): Result<AndroidSpeedTestResult> = withContext(Dispatchers.IO) {
        runCatching {
            val socket = Socket()
            socket.tcpNoDelay = true
            socket.sendBufferSize = 1024 * 1024
            socket.receiveBufferSize = 1024 * 1024
            socket.connect(InetSocketAddress(hostIp.trim(), port), 3500)
            socket.soTimeout = 5000
            socket.use { s ->
                val out = BufferedOutputStream(s.getOutputStream(), 256 * 1024)
                val inp = DataInputStream(BufferedInputStream(s.getInputStream()))

                val chunkSize = 256 * 1024
                val startJson = """{"duration_ms":$durationMs,"chunk_size":$chunkSize,"pipe_kind":"Wifi5"}"""
                    .toByteArray(Charsets.UTF_8)
                writeFrame(out, MSG_SPEED_START, 0, startJson)
                out.flush()

                val payload = ByteArray(chunkSize) { 0x5A }
                val deadline = System.currentTimeMillis() + durationMs
                var seq = 0
                while (System.currentTimeMillis() < deadline) {
                    writeFrame(out, MSG_SPEED_CHUNK, seq, payload)
                    seq++
                }
                writeFrame(out, MSG_SPEED_RESULT, seq, ByteArray(0))
                out.flush()

                val replyPayload = readFramePayload(inp)
                val obj = JSONObject(String(replyPayload, Charsets.UTF_8))
                val wireBps = obj.optDouble("wire_bps", 0.0)
                val bytesRx = obj.optLong("bytes_received", 0L)
                val elapsed = obj.optLong("elapsed_ms", durationMs)
                val mbs = (wireBps / (1024.0 * 1024.0)).coerceAtLeast(0.1)

                val summary = when {
                    mbs >= 55.0 -> "5 GHz Wi-Fi (Fast)"
                    mbs >= 22.0 -> "Wi-Fi 6 / Clean 2.4 GHz"
                    else -> "2.4 GHz / Congested Wi-Fi"
                }
                val tip = if (mbs < 25.0) {
                    "Tip: Switch the receiver to Direct 5 GHz AP or move closer for 2x-5x faster transfers."
                } else {
                    "Strong link! Ready for fast multi-GB video and backup transfers."
                }

                AndroidSpeedTestResult(
                    mbPerSec = mbs,
                    elapsedMs = elapsed,
                    bytesTransferred = bytesRx,
                    est1GbSec = 1024.0 / mbs,
                    est5GbSec = (5.0 * 1024.0) / mbs,
                    est10GbSec = (10.0 * 1024.0) / mbs,
                    linkSummary = summary,
                    tip = tip,
                )
            }
        }
    }

    private fun writeFrame(out: BufferedOutputStream, msgType: Byte, chunkIdx: Int, payload: ByteArray) {
        val header = ByteBuffer.allocate(18).order(ByteOrder.LITTLE_ENDIAN).apply {
            put(MAGIC)
            put(msgType)
            put(0.toByte())
            putInt(0)
            putInt(chunkIdx)
            putInt(payload.size)
        }.array()
        val tag = Blake3.hash16(header, payload)
        out.write(header)
        if (payload.isNotEmpty()) out.write(payload)
        out.write(tag)
    }

    private fun readFramePayload(inp: DataInputStream): ByteArray {
        val header = ByteArray(18)
        inp.readFully(header)
        val buf = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
        val payloadLen = buf.getInt(14)
        require(payloadLen in 0..(4 * 1024 * 1024)) { "Invalid reply length: $payloadLen" }
        val payload = ByteArray(payloadLen)
        if (payloadLen > 0) inp.readFully(payload)
        val tag = ByteArray(16)
        inp.readFully(tag)
        return payload
    }
}
