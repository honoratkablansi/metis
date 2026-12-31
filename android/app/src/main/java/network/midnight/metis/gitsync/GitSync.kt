package network.midnight.metis.gitsync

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

/**
 * Background Git TODO sync scheduler (`doc/GIT-SYNC.md` §3, §9.1).
 *
 * Wakes every 15 minutes when connected and asks `metis-core` which linked
 * sources are due according to their schedule (Daily `00:00` with missed-window
 * catch-up by default, or periodic `every:Nm|Nh`). Makes zero network requests
 * when no source is due.
 */
object GitSync {
    private const val WORK = "metis-git-todo-sync"

    fun schedule(context: Context) {
        val request = PeriodicWorkRequestBuilder<GitSyncWorker>(15, TimeUnit.MINUTES)
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.KEEP, request)
    }
}

class GitSyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val core = Core.get(applicationContext)
        if (core.gitSources().isEmpty()) return Result.success()
        val summary = runCatching { core.syncDueGitSources() }.getOrNull() ?: return Result.retry()
        if (summary.pulledNew > 0 || summary.pulledUpdated > 0 || summary.pushedChanges > 0) {
            MetisWidgets.updateAll(applicationContext)
        }
        return Result.success()
    }
}
