package network.midnight.metis

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import network.midnight.metis.reminders.ReminderScheduler
import uniffi.metis_ffi.MetisCore
import java.io.File

class MetisApp : Application() {
    override fun onCreate() {
        super.onCreate()
        createChannels(this)
        ReminderScheduler.ensurePeriodicCheck(this)
        network.midnight.metis.backup.Backups.schedule(this)
        network.midnight.metis.teams.TeamSync.schedule(this)
        network.midnight.metis.gitsync.GitSync.schedule(this)
    }

    companion object {
        const val CHANNEL_REMINDERS = "reminders"

        private fun createChannels(context: Context) {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_REMINDERS, context.getString(R.string.channel_reminders), NotificationManager.IMPORTANCE_HIGH)
                    .apply { description = context.getString(R.string.channel_reminders_description) },
            )
        }
    }
}

/**
 * The Rust core, opened once per process. The database lives in the app's
 * private files (`files/data/metis.db`), settings in `files/config/`.
 */
object Core {
    @Volatile private var instance: MetisCore? = null

    fun get(context: Context): MetisCore {
        instance?.let { return it }
        synchronized(this) {
            instance?.let { return it }
            val files = context.applicationContext.filesDir
            // Midnight's ZK parameter cache is found through the environment
            // ($MIDNIGHT_PP, else $XDG_CACHE_HOME or $HOME), which Android apps
            // don't have: point it at the app's cache, before Rust starts.
            val params = File(context.applicationContext.cacheDir, "midnight/zk-params").apply { mkdirs() }
            if (android.system.Os.getenv("MIDNIGHT_PP").isNullOrEmpty()) {
                android.system.Os.setenv("MIDNIGHT_PP", params.absolutePath, true)
            }
            stakeKeys(context.applicationContext)
            TlsInit.ensure(context)
            // Team keys and the wallet seed: the Android Keystore, not a keyring.
            uniffi.metis_ffi.setSecretVault(KeystoreVault(context.applicationContext))
            val core = MetisCore.open(
                File(files, "data").absolutePath,
                File(files, "config").absolutePath,
                context.applicationContext.cacheDir.absolutePath,
            )
            instance = core
            return core
        }
    }

    /**
     * Debug builds carry the stake prover keys as assets: copy them out once
     * and tell the core where they are (`METIS_STAKE_KEYS_DIR`). The core
     * checks them against the pinned hashes before use.
     */
    private fun stakeKeys(context: Context) {
        val variants = runCatching { context.assets.list("stake-keys") }.getOrNull().orEmpty()
        if (variants.isEmpty()) return
        val root = File(context.filesDir, "stake-keys")
        for (v in variants) {
            for (name in context.assets.list("stake-keys/$v").orEmpty()) {
                val out = File(root, "$v/$name")
                val size = context.assets.openFd("stake-keys/$v/$name").use { it.length }
                if (out.length() == size) continue
                out.parentFile?.mkdirs()
                context.assets.open("stake-keys/$v/$name").use { input -> out.outputStream().use { input.copyTo(it) } }
            }
        }
        android.system.Os.setenv("METIS_STAKE_KEYS_DIR", root.absolutePath, true)
    }

    /** Run [block] against the core off the main thread. */
    suspend fun <T> io(context: Context, block: (MetisCore) -> T): T =
        withContext(Dispatchers.IO) { block(get(context)) }
}
