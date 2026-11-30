package network.midnight.metis.midnight

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import network.midnight.metis.Core
import network.midnight.metis.R
import uniffi.metis_ffi.MidnightProgress

/** What the running Midnight job is doing, for the screen that started it. */
sealed interface MidnightJob {
    data object Idle : MidnightJob
    data class Running(val what: String, val step: String) : MidnightJob
    data class Done(val what: String, val message: String) : MidnightJob
    data class Failed(val what: String, val message: String) : MidnightJob
}

/**
 * Notarizing and sealing take minutes (wallet sync, proving, a block): they
 * run in a foreground service with a progress notification, so Android
 * doesn't stop the prover halfway.
 */
class NotarizeService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val kind = intent?.getStringExtra(EXTRA_KIND) ?: return START_NOT_STICKY
        val what = intent.getStringExtra(EXTRA_WHAT) ?: "Notarize"
        ensureChannel(this)
        ServiceCompat.startForeground(
            this, NOTIFICATION, notification(what, "Starting…"),
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
        )
        state.value = MidnightJob.Running(what, "Starting…")
        android.util.Log.i("MetisNotarize", "$what: started")
        scope.launch {
            val core = Core.get(this@NotarizeService)
            val progress = object : MidnightProgress {
                override fun onStep(label: String) {
                    android.util.Log.i("MetisNotarize", "$what: $label")
                    state.value = MidnightJob.Running(what, label)
                    getSystemService(NotificationManager::class.java).notify(NOTIFICATION, notification(what, label))
                }
            }
            state.value = try {
                val r = when (kind) {
                    KIND_TASK -> core.notarize(intent.getLongExtra(EXTRA_ID, -1), null, progress)
                    KIND_PROJECT -> core.notarize(null, intent.getLongExtra(EXTRA_ID, -1), progress)
                    else -> core.sealHabitWeek(intent.getStringExtra(EXTRA_WEEK)!!, progress)
                }
                MidnightJob.Done(what, r.blockHeight?.let { "Notarized in block $it" } ?: "Sent; it will be confirmed shortly")
            } catch (e: Exception) {
                MidnightJob.Failed(what, e.message ?: e.toString())
            }
            val done = state.value
            android.util.Log.i("MetisNotarize", "$what: $done")
            getSystemService(NotificationManager::class.java).notify(
                NOTIFICATION + 1,
                NotificationCompat.Builder(this@NotarizeService, CHANNEL)
                    .setSmallIcon(R.drawable.ic_notification)
                    .setContentTitle(what)
                    .setContentText(if (done is MidnightJob.Done) done.message else (done as MidnightJob.Failed).message)
                    .setAutoCancel(true)
                    .build(),
            )
            ServiceCompat.stopForeground(this@NotarizeService, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun notification(what: String, step: String) =
        NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(what)
            .setContentText(step)
            .setOngoing(true)
            .setProgress(0, 0, true)
            .setOnlyAlertOnce(true)
            .build()

    companion object {
        private const val CHANNEL = "midnight"
        private const val NOTIFICATION = 7_000
        private const val EXTRA_KIND = "kind"
        private const val EXTRA_ID = "id"
        private const val EXTRA_WEEK = "week"
        private const val EXTRA_WHAT = "what"
        private const val KIND_TASK = "task"
        private const val KIND_PROJECT = "project"
        private const val KIND_SEAL = "seal"

        private val state = MutableStateFlow<MidnightJob>(MidnightJob.Idle)
        val job: StateFlow<MidnightJob> = state.asStateFlow()

        fun clear() {
            if (state.value !is MidnightJob.Running) state.value = MidnightJob.Idle
        }

        private fun ensureChannel(context: Context) {
            context.getSystemService(NotificationManager::class.java).createNotificationChannel(
                NotificationChannel(CHANNEL, "Midnight", NotificationManager.IMPORTANCE_LOW)
                    .apply { description = "Notarizing and sealing on Midnight" },
            )
        }

        private fun start(context: Context, intent: Intent) {
            if (state.value is MidnightJob.Running) return
            ContextCompat.startForegroundService(context, intent)
        }

        fun notarizeTask(context: Context, id: Long, title: String) = start(
            context,
            Intent(context, NotarizeService::class.java).putExtra(EXTRA_KIND, KIND_TASK).putExtra(EXTRA_ID, id).putExtra(EXTRA_WHAT, "Notarizing “$title”"),
        )

        fun sealWeek(context: Context, weekStart: String) = start(
            context,
            Intent(context, NotarizeService::class.java).putExtra(EXTRA_KIND, KIND_SEAL).putExtra(EXTRA_WEEK, weekStart).putExtra(EXTRA_WHAT, "Sealing the week of $weekStart"),
        )
    }
}
