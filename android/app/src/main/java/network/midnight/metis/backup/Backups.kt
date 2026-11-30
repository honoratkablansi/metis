package network.midnight.metis.backup

import android.content.Context
import android.net.Uri
import android.util.Log
import androidx.core.content.edit
import androidx.documentfile.provider.DocumentFile
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import network.midnight.metis.Core
import java.io.File
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import java.util.concurrent.TimeUnit

/**
 * Automatic backups, as on the desktop (Settings → Backups): once a day a
 * `metis-backup-YYYYMMDD-HHMMSS.json` is written and only the newest
 * `backup_max_count` are kept. They go to a folder the user picked (a
 * Storage Access Framework tree), else to the app's private files/backups.
 */
object Backups {
    private const val TAG = "MetisBackups"
    private const val WORK = "metis-backup"
    private const val PREFS = "backups"
    private const val KEY_TREE = "tree"
    private val STAMP: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss")
    private val NAME = Regex("""metis-backup-\d{8}-\d{6}(-\d+)?\.json""")

    fun schedule(context: Context) {
        val request = PeriodicWorkRequestBuilder<BackupWorker>(1, TimeUnit.DAYS).build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.KEEP, request)
    }

    /** The folder picked for backups, if any. */
    fun folder(context: Context): Uri? =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY_TREE, null)?.let(Uri::parse)

    fun setFolder(context: Context, tree: Uri?) {
        val old = folder(context)
        if (old != null && old != tree) {
            runCatching { context.contentResolver.releasePersistableUriPermission(old, flags) }
        }
        if (tree != null) context.contentResolver.takePersistableUriPermission(tree, flags)
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit { putString(KEY_TREE, tree?.toString()) }
    }

    private const val flags = android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION or
        android.content.Intent.FLAG_GRANT_WRITE_URI_PERMISSION

    fun privateDir(context: Context): File = File(context.filesDir, "backups")

    /** Write one backup now and prune old ones. Returns where it went. */
    fun backUpNow(context: Context): String {
        val core = Core.get(context)
        val json = core.exportBackup().toByteArray()
        val keep = core.settings().backupMaxCount.coerceAtLeast(1)
        val name = "metis-backup-${LocalDateTime.now().format(STAMP)}.json"
        val tree = folder(context)?.let { DocumentFile.fromTreeUri(context, it) }
        return if (tree != null && tree.canWrite()) {
            val doc = tree.createFile("application/json", name) ?: error("can't create $name in the backup folder")
            context.contentResolver.openOutputStream(doc.uri, "wt")!!.use { it.write(json) }
            tree.listFiles().filter { it.name?.matches(NAME) == true }
                .sortedByDescending { it.name }
                .drop(keep)
                .forEach { it.delete() }
            tree.name ?: "the backup folder"
        } else {
            val dir = privateDir(context).apply { mkdirs() }
            File(dir, name).writeBytes(json)
            dir.listFiles { f -> f.name.matches(NAME) }.orEmpty()
                .sortedByDescending { it.name }
                .drop(keep)
                .forEach { it.delete() }
            "app storage"
        }
    }

    /** Backups kept in app storage, newest first. */
    fun privateBackups(context: Context): List<File> =
        privateDir(context).listFiles { f -> f.name.matches(NAME) }.orEmpty().sortedByDescending { it.name }

    internal fun runScheduled(context: Context) {
        val core = Core.get(context)
        if (!core.settings().backupAutomatic) return
        runCatching { backUpNow(context) }.onFailure { Log.w(TAG, "automatic backup failed: ${it.message}") }
    }
}

class BackupWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        Backups.runScheduled(applicationContext)
        return Result.success()
    }
}
