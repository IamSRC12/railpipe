package app.railpipe.core

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileInputStream
import java.util.zip.ZipFile

sealed class InstallStatus {
    data object Idle : InstallStatus()
    data class Preparing(val label: String) : InstallStatus()
    data class Streaming(val label: String, val entry: String) : InstallStatus()
    data class NeedsPermission(val packageName: String) : InstallStatus()
    data class PendingUserAction(val label: String) : InstallStatus()
    data class Success(val message: String) : InstallStatus()
    data class Failed(val message: String) : InstallStatus()
}

/**
 * Streams `.apk`, `.apks`, and `.xapk` packages directly from disk into [PackageInstaller.Session]
 * with a fixed 64 KiB buffer (zero full-APK RAM buffering).
 */
object ApkInstaller {

    private const val STREAM_BUFFER_BYTES = 64 * 1024

    private val _status = MutableStateFlow<InstallStatus>(InstallStatus.Idle)
    val status: StateFlow<InstallStatus> = _status.asStateFlow()

    fun isSupportedPackage(name: String): Boolean {
        val lower = name.lowercase()
        return lower.endsWith(".apk") || lower.endsWith(".apks") || lower.endsWith(".xapk")
    }

    fun canRequestPackageInstalls(context: Context): Boolean =
        context.packageManager.canRequestPackageInstalls()

    fun createInstallPermissionIntent(context: Context): Intent =
        Intent(
            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
            Uri.parse("package:${context.packageName}"),
        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    suspend fun installFromPath(context: Context, path: String) = withContext(Dispatchers.IO) {
        val file = File(path)
        if (!file.exists() || !file.isFile) {
            _status.value = InstallStatus.Failed("Package not found: $path")
            return@withContext
        }
        if (!canRequestPackageInstalls(context)) {
            _status.value = InstallStatus.NeedsPermission(context.packageName)
            return@withContext
        }

        val lower = file.name.lowercase()
        val isSplitBundle = lower.endsWith(".apks") || lower.endsWith(".xapk")

        _status.value = InstallStatus.Preparing(file.name)
        val packageInstaller = context.packageManager.packageInstaller
        var sessionId = -1

        try {
            val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                params.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
            }

            sessionId = packageInstaller.createSession(params)
            val session = packageInstaller.openSession(sessionId)
            val buffer = ByteArray(STREAM_BUFFER_BYTES)

            session.use { s ->
                if (!isSplitBundle) {
                    _status.value = InstallStatus.Streaming(file.name, file.name)
                    FileInputStream(file).use { input ->
                        s.openWrite(sanitizeEntryName(file.name), 0, file.length()).use { out ->
                            copyStream(input, out, buffer)
                            s.fsync(out)
                        }
                    }
                } else {
                    ZipFile(file).use { zip ->
                        val apkEntries = zip.entries().asSequence()
                            .filter { !it.isDirectory }
                            .filter { !it.name.startsWith("__MACOSX/") }
                            .filter { it.name.lowercase().endsWith(".apk") }
                            .toList()

                        if (apkEntries.isEmpty()) {
                            throw IllegalStateException("No .apk entries found inside ${file.name}")
                        }

                        var idx = 0
                        for (entry in apkEntries) {
                            val splitName = sanitizeEntryName(entry.name.substringAfterLast('/'), idx++)
                            val entrySize = if (entry.size >= 0L) entry.size else -1L
                            _status.value = InstallStatus.Streaming(file.name, splitName)
                            zip.getInputStream(entry).use { input ->
                                s.openWrite(splitName, 0, entrySize).use { out ->
                                    copyStream(input, out, buffer)
                                    s.fsync(out)
                                }
                            }
                        }
                    }
                }

                val receiverIntent = Intent(context, ApkInstallReceiver::class.java)
                val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
                } else {
                    PendingIntent.FLAG_UPDATE_CURRENT
                }
                val pendingIntent = PendingIntent.getBroadcast(
                    context,
                    sessionId,
                    receiverIntent,
                    flags,
                )
                _status.value = InstallStatus.PendingUserAction(file.name)
                s.commit(pendingIntent.intentSender)
            }
        } catch (t: Throwable) {
            if (sessionId >= 0) {
                runCatching { packageInstaller.abandonSession(sessionId) }
            }
            _status.value = InstallStatus.Failed(t.message ?: "APK install failed")
        }
    }

    internal fun onInstallResult(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        when (status) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val confirmIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(Intent.EXTRA_INTENT)
                }
                if (confirmIntent != null) {
                    confirmIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    runCatching { context.startActivity(confirmIntent) }
                        .onFailure { _status.value = InstallStatus.Failed("Cannot open installer prompt: ${it.message}") }
                } else {
                    _status.value = InstallStatus.Failed("Installer requested confirmation with null intent")
                }
            }
            PackageInstaller.STATUS_SUCCESS -> {
                _status.value = InstallStatus.Success("Package installed successfully")
            }
            else -> {
                val msg = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                    ?: "Install failed (status=$status)"
                _status.value = InstallStatus.Failed(msg)
            }
        }
    }

    fun clearStatus() {
        _status.value = InstallStatus.Idle
    }

    private fun copyStream(
        input: java.io.InputStream,
        out: java.io.OutputStream,
        buffer: ByteArray,
    ) {
        while (true) {
            val read = input.read(buffer)
            if (read <= 0) break
            out.write(buffer, 0, read)
        }
    }

    private fun sanitizeEntryName(name: String, index: Int = 0): String {
        val cleaned = name.replace(Regex("[^A-Za-z0-9._-]"), "_")
        return cleaned.ifBlank { "split_$index.apk" }
    }
}

/**
 * Receives commit results from [PackageInstaller.Session] and forwards them to [ApkInstaller].
 */
class ApkInstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        ApkInstaller.onInstallResult(context, intent)
    }
}
