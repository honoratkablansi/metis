package network.midnight.metis.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.launch
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.GitSourceRecord
import uniffi.metis_ffi.GitSyncSummaryRecord
import uniffi.metis_ffi.ProjectGitLinkRecord
import uniffi.metis_ffi.TaskGitProvenanceRecord

private val SCHEDULE_OPTIONS = listOf(
    "daily:00:00" to "Daily at 00:00 (default)",
    "daily:08:00" to "Daily at 08:00",
    "every:15m" to "Every 15 minutes",
    "every:30m" to "Every 30 minutes",
    "every:1h" to "Every 1 hour",
    "every:6h" to "Every 6 hours",
    "manual" to "Manual only",
)

private val PUSH_POLICY_OPTIONS = listOf(
    "on_schedule" to "On schedule / manual",
    "debounced" to "Auto after edit",
    "manual" to "Manual push only",
)

private fun formatSyncSummary(summary: GitSyncSummaryRecord): String {
    if (summary.errors.isNotEmpty()) return "Git sync error: ${summary.errors.joinToString("; ")}"
    if (summary.conflicts > 0) return "Git sync paused: ${summary.conflicts} conflict(s)"
    val parts = buildList {
        if (summary.pulledNew > 0) add("+${summary.pulledNew} pulled")
        if (summary.pulledUpdated > 0) add("~${summary.pulledUpdated} updated")
        if (summary.pushedChanges > 0) add("↑${summary.pushedChanges} pushed")
    }
    return if (parts.isEmpty()) "Git TODOs are up to date" else "Git sync: ${parts.joinToString(", ")}"
}

/** Settings → Git TODO Sync: manage global Git repositories and schedules. */
@Composable
fun GitSyncScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    val scope = rememberCoroutineScope()
    var sources by remember { mutableStateOf<List<GitSourceRecord>>(emptyList()) }
    var busy by remember { mutableStateOf(false) }
    var showAdd by remember { mutableStateOf(false) }
    var editingSchedule by remember { mutableStateOf<GitSourceRecord?>(null) }
    var confirmRemove by remember { mutableStateOf<GitSourceRecord?>(null) }

    LaunchedEffect(rev) {
        sources = vm.core { it.gitSources() }
    }

    Scaffold(
        containerColor = colors.background,
        topBar = { SimpleTopBar("Git TODO Sync", nav) },
    ) { padding ->
        LazyColumn(
            Modifier.padding(padding).fillMaxSize(),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            item {
                Text(
                    "Register remote Git TODO.md / ROADMAP.md repositories here, then link one or more to any project from its ⋮ menu. Each project can pull from multiple repos and push to at most one.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textMuted,
                )
            }
            item {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { showAdd = true }, enabled = !busy) {
                        Icon(Icons.Filled.Add, null)
                        Spacer(Modifier.width(6.dp))
                        Text("Add Repository")
                    }
                    if (sources.isNotEmpty()) {
                        OutlinedButton(
                            enabled = !busy,
                            onClick = {
                                busy = true
                                scope.launch {
                                    try {
                                        val res = vm.core { it.syncDueGitSources() }
                                        vm.changed()
                                        vm.say(formatSyncSummary(res))
                                    } catch (e: Exception) {
                                        vm.say(e.message ?: "Sync failed")
                                    } finally {
                                        busy = false
                                    }
                                }
                            },
                        ) { Text(if (busy) "Syncing…" else "Sync Due Now") }
                    }
                }
            }

            if (sources.isEmpty()) {
                item {
                    EmptyState(
                        "cloud",
                        "No Git repositories yet",
                        "Add a GitHub, GitLab, Forgejo, or raw HTTPS TODO.md repo. Default sync runs daily at 00:00.",
                        Modifier.fillMaxWidth().padding(top = 24.dp),
                    )
                }
            } else {
                items(sources, key = { it.id }) { src ->
                    Column(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(14.dp))
                            .background(colors.panel)
                            .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp))
                            .padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            MetisIcon("cloud", null, size = 18.dp, tint = colors.textMuted)
                            Spacer(Modifier.width(8.dp))
                            Column(Modifier.weight(1f)) {
                                Text(src.name, style = MaterialTheme.typography.titleMedium)
                                Text(
                                    "${src.repoUrl} (${src.branch}:${src.pathGlob})",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            IconButton(onClick = { confirmRemove = src }) {
                                Icon(Icons.Filled.Delete, "Remove ${src.name}", tint = colors.textMuted)
                            }
                        }
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "Schedule: ${src.schedule}",
                                style = MaterialTheme.typography.labelMedium,
                                color = colors.accent,
                                modifier = Modifier
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(colors.tile)
                                    .clickable { editingSchedule = src }
                                    .padding(horizontal = 8.dp, vertical = 4.dp),
                            )
                            Text(
                                if (src.hasToken) "Token saved" else "Public",
                                style = MaterialTheme.typography.labelMedium,
                                color = colors.textMuted,
                            )
                        }
                        src.lastSyncedAt?.let { ts ->
                            Text("Last synced: $ts", style = MaterialTheme.typography.labelSmall, color = colors.textMuted)
                        }
                        src.lastError?.let { err ->
                            Text(err, style = MaterialTheme.typography.labelSmall, color = colors.danger, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }

    if (showAdd) {
        AddGitSourceDialog(
            onDismiss = { showAdd = false },
            onAdd = { name, url, branch, path, sched, pushPol, token ->
                showAdd = false
                vm.mutate(success = "Added Git source “$name”") {
                    it.addGitSource(name, url, "auto", branch, path, sched, pushPol, token.ifBlank { null })
                }
            },
        )
    }

    editingSchedule?.let { src ->
        ChoiceDialog(
            title = "Schedule for “${src.name}”",
            choices = SCHEDULE_OPTIONS.map { it.first },
            label = { code -> SCHEDULE_OPTIONS.firstOrNull { it.first == code }?.second ?: code },
            selected = src.schedule,
            onDismiss = { editingSchedule = null },
        ) { chosen ->
            editingSchedule = null
            vm.mutate(success = "Schedule updated to $chosen") {
                it.updateGitSourceSchedule(src.id, chosen)
            }
        }
    }

    confirmRemove?.let { src ->
        ConfirmDialog(
            title = "Remove “${src.name}”?",
            body = "The remote link and stored token are removed. Tasks already in Metis stay untouched.",
            confirm = "Remove",
            onDismiss = { confirmRemove = null },
        ) {
            confirmRemove = null
            vm.mutate(success = "Removed “${src.name}”") { it.removeGitSource(src.id) }
        }
    }
}

@Composable
private fun AddGitSourceDialog(
    onDismiss: () -> Unit,
    onAdd: (String, String, String, String, String, String, String) -> Unit,
) {
    var name by remember { mutableStateOf("") }
    var url by remember { mutableStateOf("") }
    var branch by remember { mutableStateOf("main") }
    var path by remember { mutableStateOf("TODO.md") }
    var token by remember { mutableStateOf("") }
    var schedule by remember { mutableStateOf("daily:00:00") }
    var pushPolicy by remember { mutableStateOf("on_schedule") }
    var pickingSched by remember { mutableStateOf(false) }
    var pickingPush by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add Git TODO Repository") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(name, { name = it }, label = { Text("Short name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                OutlinedTextField(url, { url = it }, label = { Text("Repository URL") }, placeholder = { Text("https://github.com/owner/repo") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(branch, { branch = it }, label = { Text("Branch") }, singleLine = true, modifier = Modifier.weight(0.4f))
                    OutlinedTextField(path, { path = it }, label = { Text("File or glob") }, placeholder = { Text("TODO.md") }, singleLine = true, modifier = Modifier.weight(0.6f))
                }
                OutlinedTextField(token, { token = it }, label = { Text("Token (optional, Keystore)") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { pickingSched = true }, modifier = Modifier.weight(1f)) {
                        Text(schedule, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    OutlinedButton(onClick = { pickingPush = true }, modifier = Modifier.weight(1f)) {
                        Text(PUSH_POLICY_OPTIONS.firstOrNull { it.first == pushPolicy }?.second ?: pushPolicy, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = name.isNotBlank() && url.isNotBlank(),
                onClick = { onAdd(name.trim(), url.trim(), branch.trim(), path.trim(), schedule, pushPolicy, token.trim()) },
            ) { Text("Add") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )

    if (pickingSched) {
        ChoiceDialog(
            "Sync schedule",
            SCHEDULE_OPTIONS.map { it.first },
            { c -> SCHEDULE_OPTIONS.firstOrNull { it.first == c }?.second ?: c },
            schedule,
            onDismiss = { pickingSched = false },
        ) { schedule = it; pickingSched = false }
    }
    if (pickingPush) {
        ChoiceDialog(
            "Auto-push policy",
            PUSH_POLICY_OPTIONS.map { it.first },
            { c -> PUSH_POLICY_OPTIONS.firstOrNull { it.first == c }?.second ?: c },
            pushPolicy,
            onDismiss = { pickingPush = false },
        ) { pushPolicy = it; pickingPush = false }
    }
}

/**
 * Dialog opened from a project's ⋮ menu: link multiple pull repos, pick at most
 * one push target (RadioButton), and trigger manual Pull / Push / Sync.
 */
@Composable
fun ProjectGitSyncDialog(
    vm: MetisViewModel,
    projectId: Long,
    onDismiss: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    val scope = rememberCoroutineScope()
    var links by remember { mutableStateOf<List<ProjectGitLinkRecord>>(emptyList()) }
    var allSources by remember { mutableStateOf<List<GitSourceRecord>>(emptyList()) }
    var busy by remember { mutableStateOf(false) }

    LaunchedEffect(projectId, rev) {
        val (l, s) = vm.core { c -> c.projectGitLinks(projectId) to c.gitSources() }
        links = l
        allSources = s
    }

    fun runSync(pull: Boolean, push: Boolean) {
        busy = true
        scope.launch {
            try {
                val res = vm.core { it.syncProjectGit(projectId, pull, push) }
                vm.changed()
                vm.say(formatSyncSummary(res))
            } catch (e: Exception) {
                vm.say(e.message ?: "Sync failed")
            } finally {
                busy = false
            }
        }
    }

    val unlinked = allSources.filter { s -> links.none { it.sourceId == s.id } }
    val hasPush = links.any { it.canPush }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Git TODO Sync") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (links.isNotEmpty()) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Button(onClick = { runSync(true, true) }, enabled = !busy) {
                            Text(if (busy) "Syncing…" else "Sync Now")
                        }
                        OutlinedButton(onClick = { runSync(true, false) }, enabled = !busy) { Text("Pull") }
                        if (hasPush) {
                            OutlinedButton(onClick = { runSync(false, true) }, enabled = !busy) { Text("Push") }
                        }
                    }
                    Text(
                        "Linked repositories (select one Push Target, or leave all Pull-only):",
                        style = MaterialTheme.typography.labelMedium,
                        color = colors.textMuted,
                    )
                    links.forEach { link ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(10.dp))
                                .background(colors.panel)
                                .clickable {
                                    vm.mutate(success = "Push target set to “${link.sourceName}”") {
                                        it.setProjectGitPushTarget(projectId, link.sourceId)
                                    }
                                }
                                .padding(horizontal = 8.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            RadioButton(
                                selected = link.canPush,
                                onClick = {
                                    vm.mutate(success = "Push target set to “${link.sourceName}”") {
                                        it.setProjectGitPushTarget(projectId, link.sourceId)
                                    }
                                },
                            )
                            Column(Modifier.weight(1f)) {
                                Text(link.sourceName, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
                                Text(
                                    "${link.pathGlob} · " + if (link.canPush) "Pull & Push" else "Pull only",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (link.canPush) colors.accent else colors.textMuted,
                                )
                            }
                            IconButton(onClick = {
                                vm.mutate(success = "Unlinked “${link.sourceName}”") {
                                    it.unlinkProjectGit(projectId, link.sourceId)
                                }
                            }) {
                                Icon(Icons.Filled.Delete, "Unlink ${link.sourceName}", tint = colors.textMuted)
                            }
                        }
                    }
                    if (hasPush) {
                        TextButton(onClick = {
                            vm.mutate(success = "Cleared push target (all pull-only)") {
                                it.setProjectGitPushTarget(projectId, null)
                            }
                        }) { Text("Clear Push Target (Pull Only)") }
                    }
                } else {
                    Text(
                        "No Git TODO repositories linked to this project yet.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textMuted,
                    )
                }

                if (unlinked.isNotEmpty()) {
                    Spacer(Modifier.height(4.dp))
                    Text("Link repository (Pull):", style = MaterialTheme.typography.labelMedium, color = colors.textMuted)
                    unlinked.forEach { src ->
                        OutlinedButton(
                            modifier = Modifier.fillMaxWidth(),
                            onClick = {
                                vm.mutate(success = "Linked “${src.name}” (pull-only)") {
                                    it.linkProjectGit(projectId, src.id, false, false, "mirror", "auto")
                                }
                            },
                        ) { Text("+ ${src.name} (${src.pathGlob})") }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = { onDismiss(); onOpenSettings() }) { Text("Manage Repos") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}

/** Git provenance & inline conflict resolver shown in `TaskDetailScreen`. */
@Composable
fun GitTaskSection(vm: MetisViewModel, taskId: Long) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    var prov by remember { mutableStateOf<TaskGitProvenanceRecord?>(null) }

    LaunchedEffect(taskId, rev) {
        prov = vm.core { it.taskGitProvenance(taskId) }
    }
    val p = prov ?: return
    val loc = p.line?.let { "${p.sourceName} · ${p.relPath}#L$it" } ?: "${p.sourceName} · ${p.relPath}"
    val role = if (p.canPush) "Pull & Push" else "Pull only"

    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.elevated)
            .border(1.dp, if (p.hasConflict) colors.danger else colors.borderVariant, RoundedCornerShape(14.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            MetisIcon("cloud", null, size = 16.dp, tint = if (p.hasConflict) colors.danger else colors.textMuted)
            Spacer(Modifier.width(8.dp))
            Text(loc, style = MaterialTheme.typography.bodySmall, color = colors.text, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(role, style = MaterialTheme.typography.labelSmall, color = colors.textMuted)
        }
        if (p.hasConflict) {
            val remoteState = if (p.remoteChecked == true) "Completed" else "Open"
            Text(
                "Conflict — changed both locally and in Git",
                style = MaterialTheme.typography.labelMedium,
                color = colors.danger,
                fontWeight = FontWeight.Medium,
            )
            p.remoteTitle?.let { rt ->
                Text("Remote ($remoteState): $rt", style = MaterialTheme.typography.bodySmall, color = colors.textMuted)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = {
                    vm.mutate(success = "Kept local version — ready to push") {
                        it.resolveTaskGitConflict(taskId, true)
                    }
                }) { Text("Keep Mine") }
                OutlinedButton(onClick = {
                    vm.mutate(success = "Adopted remote version") {
                        it.resolveTaskGitConflict(taskId, false)
                    }
                }) { Text("Keep Remote") }
            }
        }
    }
}
