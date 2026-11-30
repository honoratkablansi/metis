package network.midnight.metis.ui.screens

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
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
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import network.midnight.metis.ui.ColorDot
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.ListPadding
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.Routes
import network.midnight.metis.ui.TaskRow
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.LabelRecord
import uniffi.metis_ffi.ProofCheck
import uniffi.metis_ffi.StatsRecord
import uniffi.metis_ffi.TaskRecord

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SimpleTopBar(title: String, nav: NavHostController, actions: @Composable () -> Unit = {}) {
    TopAppBar(
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Metis.colors.background),
        navigationIcon = { IconButton(onClick = { nav.popBackStack() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
        title = { Text(title, style = MaterialTheme.typography.headlineSmall) },
        actions = { actions() },
    )
}

// ----- search -----

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchScreen(vm: MetisViewModel, nav: NavHostController, clock: String) {
    val openTask = network.midnight.metis.ui.LocalOpenTask.current
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    val shell by vm.shell.collectAsState()
    var query by remember { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<TaskRecord>>(emptyList()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    LaunchedEffect(query, rev) { hits = vm.core { it.search(query) } }
    val q = query.trim().lowercase()
    val projects = if (q.isEmpty()) emptyList() else shell.projects.filter { it.name.lowercase().contains(q) }
    val labels = if (q.isEmpty()) emptyList() else shell.labels.filter { it.name.lowercase().contains(q) }

    Scaffold(
        containerColor = colors.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.background),
                navigationIcon = { IconButton(onClick = { nav.popBackStack() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                title = {
                    TextField(
                        query, { query = it },
                        placeholder = { Text("Search tasks, projects, labels") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        colors = TextFieldDefaults.colors(
                            focusedContainerColor = colors.background, unfocusedContainerColor = colors.background,
                            focusedIndicatorColor = colors.background, unfocusedIndicatorColor = colors.background,
                        ),
                        trailingIcon = { if (query.isNotEmpty()) IconButton(onClick = { query = "" }) { Icon(Icons.Filled.Close, "Clear") } },
                        modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("searchField"),
                    )
                },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.padding(padding).fillMaxSize(), contentPadding = ListPadding) {
            if (q.isNotEmpty() && hits.isEmpty() && projects.isEmpty() && labels.isEmpty()) {
                item { EmptyState("search", "No results", "Nothing matches “$query”.") }
            }
            items(projects, key = { "p${it.id}" }) { p ->
                ResultRow(if (p.isInbox) "inbox" else "folder", (if (p.emoji.isNotEmpty()) p.emoji + " " else "") + p.name, "Project") { nav.navigate(Routes.project(p.id)) }
            }
            items(labels, key = { "l${it.id}" }) { l ->
                ResultRow("tag", "@" + l.name, "Label") { nav.navigate(Routes.label(l.id)) }
            }
            items(hits, key = { "t${it.id}" }) { t ->
                TaskRow(t, clock, onToggle = { vm.toggleChecked(t.id, !t.checked, t.content) }, onOpen = { openTask(t.id) })
            }
        }
    }
}

@Composable
private fun ResultRow(icon: String, title: String, kind: String, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MetisIcon(icon, null, size = 20.dp)
        Spacer(Modifier.width(12.dp))
        Text(title, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
        Text(kind, style = MaterialTheme.typography.labelMedium, color = Metis.colors.textMuted)
    }
}

// ----- labels -----

@Composable
fun LabelsScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val shell by vm.shell.collectAsState()
    var editing by remember { mutableStateOf<LabelRecord?>(null) }
    var adding by remember { mutableStateOf(false) }
    Scaffold(
        containerColor = colors.background,
        topBar = {
            SimpleTopBar("Labels", nav) {
                IconButton(onClick = { adding = true }) { Icon(Icons.Filled.Add, "New label") }
            }
        },
    ) { padding ->
        if (shell.labels.isEmpty()) {
            EmptyState("tag", "No labels yet", "Type @name in Quick Add, or tap + to make one.", Modifier.padding(padding))
            return@Scaffold
        }
        LazyColumn(Modifier.padding(padding).fillMaxSize(), contentPadding = ListPadding) {
            items(shell.labels, key = { it.id }) { l ->
                var menu by remember { mutableStateOf(false) }
                Row(
                    Modifier.fillMaxWidth().clickable { nav.navigate(Routes.label(l.id)) }.padding(start = 16.dp, top = 4.dp, bottom = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ColorDot(l.color)
                    Spacer(Modifier.width(12.dp))
                    Text(l.name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                    if (l.openCount > 0) Text("${l.openCount}", color = colors.textMuted)
                    Box {
                        IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "Label menu", tint = colors.textMuted) }
                        DropdownMenu(menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(text = { Text("Edit") }, onClick = { menu = false; editing = l })
                            DropdownMenuItem(text = { Text("Delete", color = colors.danger) }, onClick = {
                                menu = false
                                vm.mutate(success = "Deleted @${l.name}") { it.deleteLabel(l.id) }
                            })
                        }
                    }
                }
            }
        }
    }
    if (adding) {
        TextPromptDialog("New label", "Label name", "", "Add", onDismiss = { adding = false }) { name ->
            vm.mutate { it.addLabel(name) }
            adding = false
        }
    }
    editing?.let { l ->
        var name by remember(l.id) { mutableStateOf(l.name) }
        var color by remember(l.id) { mutableStateOf(l.color) }
        AlertDialog(
            onDismissRequest = { editing = null },
            title = { Text("Edit label") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    ColorPicker(color) { color = it }
                }
            },
            confirmButton = {
                TextButton(enabled = name.isNotBlank(), onClick = {
                    vm.mutate { it.updateLabel(l.id, name.trim(), color) }
                    editing = null
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { editing = null }) { Text("Cancel") } },
        )
    }
}

// ----- productivity -----

@Composable
fun StatsScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    var stats by remember { mutableStateOf<StatsRecord?>(null) }
    LaunchedEffect(rev) { stats = vm.core { it.stats(14) } }
    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Productivity", nav) }) { padding ->
        val s = stats ?: return@Scaffold
        Column(Modifier.padding(padding).padding(16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                StatTile("Today", "${s.completedToday}/${s.dailyGoal}", Modifier.weight(1f))
                StatTile("This week", "${s.completedWeek}/${s.weeklyGoal}", Modifier.weight(1f))
                StatTile("Streak", "${s.streak} d", Modifier.weight(1f))
            }
            Text("Completed, last 14 days", style = MaterialTheme.typography.titleSmall)
            val max = (s.lastDays.maxOfOrNull { it.count } ?: 0).coerceAtLeast(1)
            Row(
                Modifier.fillMaxWidth().height(160.dp).clip(RoundedCornerShape(14.dp)).background(colors.panel).padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.Bottom,
            ) {
                s.lastDays.forEach { d ->
                    Column(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.Bottom, horizontalAlignment = Alignment.CenterHorizontally) {
                        if (d.count > 0) Text("${d.count}", style = MaterialTheme.typography.labelSmall, color = colors.textMuted)
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .fillMaxHeight(0.75f * d.count / max + 0.02f)
                                .clip(RoundedCornerShape(topStart = 4.dp, topEnd = 4.dp))
                                .background(if (d.date == Dates.iso(Dates.today())) colors.accent else colors.textMuted.copy(alpha = 0.5f)),
                        )
                        Text(Dates.date(d.date)!!.dayOfWeek.name.take(1), style = MaterialTheme.typography.labelSmall, color = colors.textMuted)
                    }
                }
            }
            Text(
                "Goals are set in Settings → Productivity. The streak counts days, ending today, with at least the daily goal done.",
                style = MaterialTheme.typography.bodySmall,
                color = colors.textMuted,
            )
        }
    }
}

@Composable
private fun StatTile(title: String, value: String, modifier: Modifier) {
    val colors = Metis.colors
    Column(modifier.clip(RoundedCornerShape(14.dp)).background(colors.tile).padding(14.dp)) {
        Text(value, style = MaterialTheme.typography.headlineSmall)
        Text(title, style = MaterialTheme.typography.labelMedium, color = colors.textMuted)
    }
}

// ----- notarization proofs -----

/** Check a `.metis-proof.json` file: offline, then against the indexer. */
@Composable
fun VerifyProofScreen(vm: MetisViewModel, nav: NavHostController, uri: Uri?) {
    val colors = Metis.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var result by remember { mutableStateOf<ProofCheck?>(null) }
    var busy by remember { mutableStateOf(false) }
    var offline by remember { mutableStateOf(false) }
    var picked by remember { mutableStateOf(uri) }

    fun check(u: Uri) {
        busy = true
        result = null
        scope.launch {
            result = try {
                val bytes = withContext(Dispatchers.IO) { context.contentResolver.openInputStream(u)?.use { it.readBytes() } }
                    ?: throw IllegalStateException("can't read the file")
                vm.core { it.verifyProof(bytes, offline) }
            } catch (e: Exception) {
                ProofCheck(3, e.message ?: e.toString())
            }
            busy = false
        }
    }

    LaunchedEffect(uri) { uri?.let(::check) }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { u ->
        if (u != null) { picked = u; check(u) }
    }

    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Verify a proof", nav) }) { padding ->
        Column(Modifier.padding(padding).padding(16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(
                "A .metis-proof.json file shows that a task or project existed in a given form no later than a Midnight block. " +
                    "The offline check opens the commitment; the on-chain check asks a public Midnight indexer.",
                style = MaterialTheme.typography.bodyMedium,
                color = colors.textMuted,
            )
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Offline only (no network)", modifier = Modifier.weight(1f))
                Switch(offline, { offline = it })
            }
            Button(
                onClick = { open.launch(arrayOf("application/json", "application/octet-stream", "*/*")) },
                colors = ButtonDefaults.buttonColors(containerColor = colors.accent, contentColor = colors.onAccent),
            ) { Text("Choose a proof file") }
            if (picked != null && !busy) {
                TextButton(onClick = { picked?.let(::check) }) { Text("Check again") }
            }
            if (busy) Text("Checking…", color = colors.textMuted)
            result?.let { r ->
                val (title, tint) = when (r.code) {
                    0 -> "Valid" to colors.text
                    1 -> "Not valid" to colors.danger
                    else -> "Couldn't check" to colors.textMuted
                }
                Column(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(if (r.code == 0) colors.selected else colors.panel).padding(14.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        MetisIcon("shield-check", null, tint = tint)
                        Spacer(Modifier.width(8.dp))
                        Text(title, style = MaterialTheme.typography.titleMedium, color = tint)
                    }
                    Spacer(Modifier.height(8.dp))
                    Text(r.message, style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
}
