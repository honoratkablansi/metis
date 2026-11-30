package network.midnight.metis.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.LocalOpenTask
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.FeedRecord
import uniffi.metis_ffi.TeamIdentityRecord
import uniffi.metis_ffi.TeamViewRecord

/** Activity: every team's feed, join requests, and Vouch / Doubt on shared weeks. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ActivityScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    val openTask = LocalOpenTask.current
    var identity by remember { mutableStateOf<TeamIdentityRecord?>(null) }
    var loaded by remember { mutableStateOf(false) }
    var views by remember { mutableStateOf<List<TeamViewRecord>>(emptyList()) }
    var filter by remember { mutableStateOf<Long?>(null) }
    var joining by remember { mutableStateOf(false) }
    var syncing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Held here, not in the set-up panel: making the identity replaces that
    // panel with the feed, and the phrase must still be shown once.
    var phrase by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(rev) {
        val (id, vs) = vm.core { c ->
            val id = c.teamIdentity()
            val vs = if (id == null) emptyList() else c.teams().mapNotNull { t -> runCatching { c.teamView(t.id) }.getOrNull() }
            id to vs
        }
        identity = id
        views = vs
        loaded = true
    }

    fun syncAll() {
        syncing = true
        vm.mutate(then = { syncing = false }) { c ->
            c.teams().forEach { t ->
                runCatching { c.syncTeam(t.id) }.onFailure { e -> error = "${t.name}: ${e.message}" }
            }
        }
    }

    Scaffold(
        containerColor = colors.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.background),
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        MetisIcon("flame", null, size = 26.dp)
                        Spacer(Modifier.width(10.dp))
                        Text("Activity", style = MaterialTheme.typography.headlineSmall)
                    }
                },
                actions = {
                    if (identity != null) {
                        IconButton(onClick = { joining = true }) { Icon(Icons.Filled.PersonAdd, "Join a team") }
                        IconButton(onClick = { syncAll() }) { Icon(Icons.Filled.Refresh, "Sync teams") }
                    }
                },
            )
        },
    ) { padding ->
        if (!loaded) return@Scaffold
        if (identity == null) {
            SetUpTeams(vm, Modifier.padding(padding)) { phrase = it }
            return@Scaffold
        }
        PullToRefreshBox(isRefreshing = syncing, onRefresh = { syncAll() }, modifier = Modifier.padding(padding).fillMaxSize()) {
            LazyColumn(Modifier.fillMaxSize()) {
                if (views.size > 1) {
                    item {
                        Row(
                            Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 4.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            FilterChip(filter == null, { filter = null }, label = { Text("All teams") })
                            views.forEach { v -> FilterChip(filter == v.team.id, { filter = v.team.id }, label = { Text(v.team.name) }) }
                        }
                    }
                }
                val shown = views.filter { filter == null || it.team.id == filter }
                // Join requests a lead can answer.
                shown.filter { it.iAmLead }.forEach { v ->
                    v.people.filter { it.role == "requested" }.forEach { p ->
                        item(key = "req-${v.team.id}-${p.id}") {
                            Row(
                                Modifier.padding(horizontal = 16.dp, vertical = 6.dp).fillMaxWidth()
                                    .clip(RoundedCornerShape(14.dp)).background(colors.selected).padding(12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text("${p.name} asks to join ${v.team.name}", modifier = Modifier.weight(1f))
                                TextButton(onClick = { vm.mutate(success = "Declined ${p.name}") { it.teamRemove(v.team.id, p.id) } }) { Text("Decline") }
                                Button(
                                    onClick = { vm.mutate(success = "${p.name} joined ${v.team.name}") { it.teamAccept(v.team.id, p.id) } },
                                    colors = ButtonDefaults.buttonColors(containerColor = colors.accent, contentColor = colors.onAccent),
                                ) { Text("Accept") }
                            }
                        }
                    }
                }
                val feed = shown.flatMap { v -> v.feed.map { v to it } }.sortedByDescending { it.second.time }
                if (views.isEmpty()) {
                    item { EmptyState("flame", "No teams yet", "Share a project from its ⋮ menu, or join a team with an invite.") }
                } else if (feed.isEmpty()) {
                    item { EmptyState("flame", "No activity yet", "Comments, status changes and shared habit weeks show up here.") }
                }
                items(feed, key = { "${it.first.team.id}-${it.second.id}" }) { (v, f) ->
                    FeedRow(v, f, showTeam = filter == null && views.size > 1, onOpen = { f.taskItemId?.let(openTask) }) { met ->
                        vm.mutate(success = if (met) "Vouched" else "Doubted") { it.vouch(v.team.id, f.id, met) }
                    }
                }
            }
        }
    }
    if (joining) JoinTeamDialog(vm, null, onDismiss = { joining = false })
    phrase?.let { RecoveryPhraseDialog(it) { phrase = null } }
    error?.let { e ->
        AlertDialog(onDismissRequest = { error = null }, title = { Text("Sync failed") }, text = { Text(e) }, confirmButton = { TextButton(onClick = { error = null }) { Text("OK") } })
    }
}

@Composable
private fun FeedRow(v: TeamViewRecord, f: FeedRecord, showTeam: Boolean, onOpen: () -> Unit, onVouch: (Boolean) -> Unit) {
    val colors = Metis.colors
    Column(
        Modifier.fillMaxWidth().clickable(enabled = f.taskItemId != null, onClick = onOpen).padding(horizontal = 16.dp, vertical = 10.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(if (f.authorIsMe) "You" else f.author, style = MaterialTheme.typography.titleSmall)
            Spacer(Modifier.width(6.dp))
            Text(f.text, style = MaterialTheme.typography.bodyMedium, color = if (f.applied) colors.text else colors.textMuted, modifier = Modifier.weight(1f), maxLines = 3)
        }
        val meta = listOfNotNull(f.taskTitle, if (showTeam) v.team.name else null, f.time.take(16).replace('T', ' ')).joinToString(" · ")
        Text(meta, style = MaterialTheme.typography.labelMedium, color = colors.textMuted)
        if (f.kind == "habit.week") {
            Row(Modifier.padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("✓ ${f.vouched}  ✗ ${f.doubted}", style = MaterialTheme.typography.labelLarge, color = colors.textMuted)
                if (!f.authorIsMe && !f.answered) {
                    OutlinedButton(onClick = { onVouch(true) }) { Text("Vouch") }
                    OutlinedButton(onClick = { onVouch(false) }) { Text("Doubt") }
                }
            }
        }
    }
}

/** First use of Teams: a name and an identity, with its recovery phrase shown once. */
@Composable
private fun SetUpTeams(vm: MetisViewModel, modifier: Modifier, onPhrase: (String) -> Unit) {
    val colors = Metis.colors
    var name by remember { mutableStateOf("") }
    Column(modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Text("Teams", style = MaterialTheme.typography.headlineSmall)
        Text(
            "Share a project with people you choose. Everything is signed and end-to-end encrypted on this phone; " +
                "a relay only passes sealed events along. To start, this phone needs a team identity.",
            color = colors.textMuted,
        )
        OutlinedTextField(
            name, { name = it },
            label = { Text("Your name (teammates see it)") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words),
            modifier = Modifier.fillMaxWidth().testTag("teamName"),
        )
        Button(
            enabled = name.isNotBlank(),
            onClick = {
                var p = ""
                vm.mutate(then = { onPhrase(p) }) { p = it.createTeamIdentity(name.trim()) }
            },
            colors = ButtonDefaults.buttonColors(containerColor = colors.accent, contentColor = colors.onAccent),
        ) { Text("Make my team identity") }
        Text("Its keys stay in this phone's Android Keystore.", style = MaterialTheme.typography.bodySmall, color = colors.textMuted)
    }
}

@Composable
fun RecoveryPhraseDialog(phrase: String, onDone: () -> Unit) {
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = {},
        title = { Text("Your recovery phrase") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Write these 24 words down and keep them safe. They replace your key if this phone is lost. Metis doesn't keep them and won't show them again.")
                Text(
                    phrase,
                    style = MaterialTheme.typography.bodyLarge,
                    modifier = Modifier.clip(RoundedCornerShape(10.dp)).background(Metis.colors.panel).padding(12.dp).testTag("phrase"),
                )
            }
        },
        confirmButton = { TextButton(onClick = onDone) { Text("I wrote it down") } },
        dismissButton = {
            TextButton(onClick = {
                val cm = context.getSystemService(ClipboardManager::class.java)
                cm.setPrimaryClip(ClipData.newPlainText("Metis recovery phrase", phrase).apply {
                    description.extras = android.os.PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
                })
            }) { Text("Copy") }
        },
    )
}

/** Join with an invite: pasted, or opened from a file / shared text. */
@Composable
fun JoinTeamDialog(vm: MetisViewModel, initial: String?, onDismiss: () -> Unit) {
    var text by remember { mutableStateOf(initial.orEmpty()) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Join a team") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Paste the invite a team lead sent you. Once they accept you, the team's project appears here.")
                OutlinedTextField(text, { text = it }, label = { Text("Invite") }, minLines = 3, maxLines = 6, modifier = Modifier.fillMaxWidth().testTag("invite"))
            }
        },
        confirmButton = {
            TextButton(enabled = text.isNotBlank(), onClick = {
                vm.mutate(success = "Asked to join. You're in once a lead accepts.") { it.joinTeam(text) }
                onDismiss()
            }) { Text("Ask to join") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Share a project with a new team through a relay. */
@Composable
fun ShareProjectDialog(vm: MetisViewModel, projectId: Long, onDismiss: () -> Unit) {
    var relay by remember { mutableStateOf("https://") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Share with a team") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Teammates exchange signed, encrypted events through a relay (`metis relay`, self-hostable). It can't read them.")
                OutlinedTextField(
                    relay, { relay = it },
                    label = { Text("Relay address") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                    modifier = Modifier.fillMaxWidth().testTag("relay"),
                )
            }
        },
        confirmButton = {
            TextButton(enabled = relay.length > "https://".length, onClick = {
                vm.mutate(success = "Shared. Invite people from the project's ⋮ menu.") { it.createTeam(projectId, relay.trim()) }
                onDismiss()
            }) { Text("Share") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Send an invite through the share sheet. */
fun shareInvite(context: Context, team: String, invite: String) {
    val send = Intent(Intent.ACTION_SEND)
        .setType("text/plain")
        .putExtra(Intent.EXTRA_SUBJECT, "Join $team on Metis")
        .putExtra(Intent.EXTRA_TEXT, invite)
    context.startActivity(Intent.createChooser(send, "Send the invite privately"))
}

/** A team's people: roles, and Remove for leads. */
@Composable
fun TeamMembersDialog(vm: MetisViewModel, teamId: Long, onDismiss: () -> Unit) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    var view by remember { mutableStateOf<TeamViewRecord?>(null) }
    LaunchedEffect(rev) { view = runCatching { vm.core { it.teamView(teamId) } }.getOrNull() }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(view?.team?.name ?: "Team") },
        text = {
            val v = view ?: return@AlertDialog
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text("Relay: ${v.team.carrier}", style = MaterialTheme.typography.bodySmall, color = colors.textMuted)
                Spacer(Modifier.height(8.dp))
                v.people.forEach { p ->
                    Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(p.name + if (p.isMe) " (you)" else "")
                            Text(
                                when (p.role) { "lead" -> "Lead"; "member" -> "Member"; "requested" -> "Asking to join"; else -> "Removed" },
                                style = MaterialTheme.typography.labelMedium,
                                color = colors.textMuted,
                            )
                        }
                        if (v.iAmLead && !p.isMe && p.role == "requested") {
                            TextButton(onClick = { vm.mutate { it.teamAccept(teamId, p.id) } }) { Text("Accept") }
                        }
                        if (v.iAmLead && !p.isMe && (p.role == "member" || p.role == "requested")) {
                            TextButton(onClick = { vm.mutate { it.teamRemove(teamId, p.id) } }) { Text("Remove", color = colors.danger) }
                        }
                    }
                }
                if (v.rejected > 0) {
                    Text("${v.rejected} events failed verification and were ignored.", color = colors.danger, style = MaterialTheme.typography.bodySmall)
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}

/** Task Details' Team section: who's doing it, status, and the thread. */
@Composable
fun TeamTaskSection(vm: MetisViewModel, itemId: Long) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    var task by remember { mutableStateOf<uniffi.metis_ffi.TeamTaskRecord?>(null) }
    var thread by remember { mutableStateOf<List<FeedRecord>>(emptyList()) }
    var comment by remember { mutableStateOf("") }
    LaunchedEffect(itemId, rev) {
        val (t, th) = vm.core { c -> c.teamTask(itemId) to c.teamThread(itemId) }
        task = t
        thread = th
    }
    val t = task ?: return
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(colors.panel)
            .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text("Team", style = MaterialTheme.typography.titleMedium)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                when {
                    t.committedIsMe -> "You're doing it"
                    t.committed != null -> "${t.committed} is doing it"
                    else -> "Nobody has taken it"
                },
                modifier = Modifier.weight(1f),
            )
            if (t.committed == null) {
                Button(onClick = { vm.mutate(success = "It's yours") { it.teamCommit(itemId, true) } }, colors = ButtonDefaults.buttonColors(containerColor = colors.accent, contentColor = colors.onAccent)) { Text("I'll do this") }
            } else if (t.committedIsMe) {
                TextButton(onClick = { vm.mutate { it.teamCommit(itemId, false) } }) { Text("Let it go") }
            }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf("in_progress" to "In progress", "blocked" to "Blocked", "done" to "Done").forEach { (key, label) ->
                FilterChip(t.status == key, { vm.mutate { it.teamSetStatus(itemId, key, null) } }, label = { Text(label) })
            }
        }
        t.statusReason?.takeIf { it.isNotBlank() }?.let { Text("Reason: $it", style = MaterialTheme.typography.bodySmall, color = colors.textMuted) }
        thread.forEach { f ->
            Text(buildString { append(if (f.authorIsMe) "You" else f.author); append(" "); append(f.text) }, style = MaterialTheme.typography.bodyMedium)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            fun send() {
                val text = comment
                if (text.isBlank()) return
                comment = ""
                vm.mutate { it.teamComment(itemId, text) }
            }
            OutlinedTextField(
                comment, { comment = it },
                placeholder = { Text("Comment for the team…") },
                keyboardOptions = KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Send),
                keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSend = { send() }),
                modifier = Modifier.weight(1f).testTag("teamComment"),
            )
            TextButton(enabled = comment.isNotBlank(), onClick = { send() }) { Text("Send") }
        }
    }
}
