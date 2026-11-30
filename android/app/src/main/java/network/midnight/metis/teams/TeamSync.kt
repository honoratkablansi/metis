package network.midnight.metis.teams

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import network.midnight.metis.Core
import network.midnight.metis.widget.MetisWidgets
import java.util.concurrent.TimeUnit

/** Teams sync in the background every 15 minutes when there's a network. */
object TeamSync {
    private const val WORK = "metis-team-sync"

    fun schedule(context: Context) {
        val request = PeriodicWorkRequestBuilder<TeamSyncWorker>(15, TimeUnit.MINUTES)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.KEEP, request)
    }
}

class TeamSyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val core = Core.get(applicationContext)
        if (core.teamIdentity() == null) return Result.success()
        if (core.syncAllTeams() > 0) MetisWidgets.updateAll(applicationContext)
        return Result.success()
    }
}
