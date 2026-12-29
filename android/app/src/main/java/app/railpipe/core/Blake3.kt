package app.railpipe.core

/**
 * Compact, zero-dependency BLAKE3 hasher for verifying RPIP wire frames in pure Kotlin
 * (used by [SpeedTestClient] without needing extra Gradle dependencies).
 */
object Blake3 {
    private val IV = intArrayOf(
        0x6A09E667, 0xBB67AE85.toInt(), 0x3C6EF372, 0xA54FF53A.toInt(),
        0x510E527F, 0x9B05688C.toInt(), 0x1F83D9AB, 0x5BE0CD19,
    )
    private val MSG_PERM = intArrayOf(2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
    private const val CHUNK_START = 1 shl 0
    private const val CHUNK_END = 1 shl 1
    private const val PARENT = 1 shl 2
    private const val ROOT = 1 shl 3

    private fun rotr(x: Int, n: Int): Int = (x ushr n) or (x shl (32 - n))

    private fun g(state: IntArray, a: Int, b: Int, c: Int, d: Int, mx: Int, my: Int) {
        state[a] = state[a] + state[b] + mx
        state[d] = rotr(state[d] xor state[a], 16)
        state[c] = state[c] + state[d]
        state[b] = rotr(state[b] xor state[c], 12)
        state[a] = state[a] + state[b] + my
        state[d] = rotr(state[d] xor state[a], 8)
        state[c] = state[c] + state[d]
        state[b] = rotr(state[b] xor state[c], 7)
    }

    private fun round(state: IntArray, m: IntArray) {
        g(state, 0, 4, 8, 12, m[0], m[1])
        g(state, 1, 5, 9, 13, m[2], m[3])
        g(state, 2, 6, 10, 14, m[4], m[5])
        g(state, 3, 7, 11, 15, m[6], m[7])
        g(state, 0, 5, 10, 15, m[8], m[9])
        g(state, 1, 6, 11, 12, m[10], m[11])
        g(state, 2, 7, 8, 13, m[12], m[13])
        g(state, 3, 4, 9, 14, m[14], m[15])
    }

    private fun compress(cv: IntArray, blockWords: IntArray, counter: Long, blockLen: Int, flags: Int): IntArray {
        val state = intArrayOf(
            cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
            IV[0], IV[1], IV[2], IV[3],
            counter.toInt(), (counter ushr 32).toInt(), blockLen, flags,
        )
        var m = blockWords.copyOf()
        for (r in 0 until 7) {
            round(state, m)
            if (r < 6) {
                val next = IntArray(16)
                for (i in 0 until 16) next[i] = m[MSG_PERM[i]]
                m = next
            }
        }
        for (i in 0 until 8) {
            state[i] = state[i] xor state[i + 8]
            state[i + 8] = state[i + 8] xor cv[i]
        }
        return state
    }

    private fun wordsFromSlice(data: ByteArray, offset: Int, len: Int): IntArray {
        val w = IntArray(16)
        for (i in 0 until 16) {
            val base = offset + i * 4
            val b0 = if (base < offset + len) data[base].toInt() and 0xFF else 0
            val b1 = if (base + 1 < offset + len) data[base + 1].toInt() and 0xFF else 0
            val b2 = if (base + 2 < offset + len) data[base + 2].toInt() and 0xFF else 0
            val b3 = if (base + 3 < offset + len) data[base + 3].toInt() and 0xFF else 0
            w[i] = b0 or (b1 shl 8) or (b2 shl 16) or (b3 shl 24)
        }
        return w
    }

    private fun parentCv(left: IntArray, right: IntArray): IntArray {
        val combined = IntArray(16)
        System.arraycopy(left, 0, combined, 0, 8)
        System.arraycopy(right, 0, combined, 8, 8)
        return compress(IV, combined, 0L, 64, PARENT).copyOf(8)
    }

    fun hash16(header: ByteArray, payload: ByteArray): ByteArray {
        val full = ByteArray(header.size + payload.size)
        System.arraycopy(header, 0, full, 0, header.size)
        System.arraycopy(payload, 0, full, header.size, payload.size)
        return hash(full).copyOf(16)
    }

    fun hash(data: ByteArray): ByteArray {
        val cvStack = ArrayDeque<IntArray>()
        var chunkCounter = 0L
        var pos = 0
        val total = data.size

        while (total - pos > 1024) {
            var cv = IV.copyOf()
            for (bi in 0 until 16) {
                val fl = (if (bi == 0) CHUNK_START else 0) or (if (bi == 15) CHUNK_END else 0)
                cv = compress(cv, wordsFromSlice(data, pos + bi * 64, 64), chunkCounter, 64, fl).copyOf(8)
            }
            chunkCounter++
            var tc = chunkCounter
            while ((tc and 1L) == 0L) {
                cv = parentCv(cvStack.removeLast(), cv)
                tc = tc ushr 1
            }
            cvStack.addLast(cv)
            pos += 1024
        }

        val remLen = total - pos
        var cv = IV.copyOf()
        var outWords: IntArray
        if (remLen == 0) {
            val fl = CHUNK_START or CHUNK_END or (if (cvStack.isEmpty()) ROOT else 0)
            outWords = compress(cv, IntArray(16), chunkCounter, 0, fl)
        } else {
            val numBlocks = (remLen + 63) / 64
            for (bi in 0 until numBlocks - 1) {
                val fl = if (bi == 0) CHUNK_START else 0
                cv = compress(cv, wordsFromSlice(data, pos + bi * 64, 64), chunkCounter, 64, fl).copyOf(8)
            }
            val lastOff = pos + (numBlocks - 1) * 64
            val lastLen = total - lastOff
            val fl = (if (numBlocks == 1) CHUNK_START else 0) or CHUNK_END or (if (cvStack.isEmpty()) ROOT else 0)
            outWords = compress(cv, wordsFromSlice(data, lastOff, lastLen), chunkCounter, lastLen, fl)
        }

        if (cvStack.isNotEmpty()) {
            var cur = outWords.copyOf(8)
            while (cvStack.size > 1) {
                cur = parentCv(cvStack.removeLast(), cur)
            }
            val combined = IntArray(16)
            val left = cvStack.removeLast()
            System.arraycopy(left, 0, combined, 0, 8)
            System.arraycopy(cur, 0, combined, 8, 8)
            outWords = compress(IV, combined, 0L, 64, PARENT or ROOT)
        }

        val out = ByteArray(32)
        for (i in 0 until 8) {
            val w = outWords[i]
            out[i * 4] = (w and 0xFF).toByte()
            out[i * 4 + 1] = ((w ushr 8) and 0xFF).toByte()
            out[i * 4 + 2] = ((w ushr 16) and 0xFF).toByte()
            out[i * 4 + 3] = ((w ushr 24) and 0xFF).toByte()
        }
        return out
    }
}
