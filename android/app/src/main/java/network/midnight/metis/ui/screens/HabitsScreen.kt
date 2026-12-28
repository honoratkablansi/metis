package network.midnight.metis.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.HabitDotMatrixCard
import network.midnight.metis.ui.HabitsSplitTimeline
import network.midnight.metis.ui.ListPadding
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.SegmentedModeToggle
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.HabitDraftRecord
import uniffi.metis_ffi.HabitRow
import uniffi.metis_ffi.HabitWeek

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HabitsScreen(vm: MetisViewModel) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    var offset by rememberSaveable { mutableIntStateOf(0) }
    var viewMode by rememberSaveable { mutableIntStateOf(0) } // 0 = Cards (dot-matrix), 1 = 5-day Timeline
    var week by remember { mutableStateOf<HabitWeek?>(null) }
    var historyByHabit by remember { mutableStateOf<Map<Long, List<List<Boolean>>>>(emptyMap()) }
    var editing by remember { mutableStateOf<Pair<Long?, HabitDraftRecord>?>(null) }

    var sealing by remember { mutableStateOf(false) }
    var seal by remember { mutableStateOf<uniffi.metis_ffi.NotarizationRecord?>(null) }
    val job by network.midnight.metis.midnight.NotarizeService.job.collectAsState()
    LaunchedEffect(rev, offset, job) {
        val currentWeek = vm.core { it.habitWeek(offset) }
        week = currentWeek
        val pastWeeks = vm.core { c ->
            (-3..0).map { delta -> if (delta == 0) currentWeek else c.habitWeek(offset + delta) }
        }
        val byHabit = mutableMapOf<Long, List<List<Boolean>>>()
        currentWeek.habits.forEach { h ->
            byHabit[h.id] = pastWeeks.map { pw ->
                pw.habits.firstOrNull { it.id == h.id }?.checks ?: List(7) { false }
            }
        }
        historyByHabit = byHabit
        sealing = uniffi.metis_ffi.midnightAvailable() && vm.core { it.midnightSettings().enabled }
        seal = vm.core { it.habitWeekSeal(currentWeek.start) }
    }

    Scaffold(
        containerColor = colors.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.background),
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        MetisIcon("target", null, size = 26.dp, tint = colors.filter("habits"))
                        Spacer(Modifier.width(10.dp))
                        Text("Habits", style = MaterialTheme.typography.headlineSmall)
                    }
                },
                actions = {
                    val ctx = androidx.compose.ui.platform.LocalContext.current
                    SegmentedModeToggle(
                        options = listOf("Cards", "Timeline"),
                        selectedIndex = viewMode,
                        onSelect = { viewMode = it },
                    )
                    week?.let { w ->
                        if (sealing) {
                            TextButton(onClick = {
                                if (offset > 0) vm.say("That week hasn't started") else network.midnight.metis.midnight.NotarizeService.sealWeek(ctx, w.start)
                            }) { Text(if (seal == null) "Seal" else "Sealed") }
                        }
                    }
                    IconButton(onClick = { editing = null to HabitDraftRecord("", "", "green", 7, null) }) {
                        Icon(Icons.Filled.Add, "Add habit")
                    }
                },
            )
        },
    ) { padding ->
        val w = week ?: return@Scaffold
        Column(Modifier.padding(padding).fillMaxSize()) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { offset-- }) { Icon(Icons.AutoMirrored.Filled.KeyboardArrowLeft, "Previous week") }
                Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(Dates.weekRange(Dates.date(w.start)!!), style = MaterialTheme.typography.titleMedium)
                    Text(
                        when (offset) { 0 -> "This week"; -1 -> "Last week"; 1 -> "Next week"; else -> if (offset < 0) "${-offset} weeks ago" else "In $offset weeks" } +
                            if (w.total > 0) " · ${w.onTrack}/${w.total} on track" else "",
                        style = MaterialTheme.typography.labelMedium,
                        color = colors.textMuted,
                    )
                }
                IconButton(onClick = { offset++ }, enabled = offset < 0) { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, "Next week") }
            }
            if (w.habits.isEmpty()) {
                EmptyState("target", "No habits yet", "Add a habit and a weekly target, then tick the days you do it.")
                return@Column
            }
            if (viewMode == 1) {
                HabitsSplitTimeline(
                    week = w,
                    onToggleDay = { hid, day -> vm.mutate { it.toggleHabitDay(hid, day) } },
                )
            } else {
                val groups = w.habits.groupBy { it.projectName }
                LazyColumn(contentPadding = ListPadding) {
                    groups.forEach { (project, habits) ->
                        item(key = "h-$project") {
                            Row(Modifier.padding(start = 16.dp, top = 16.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                                Box(Modifier.size(6.dp).clip(CircleShape).background(colors.text))
                                Spacer(Modifier.width(8.dp))
                                Text(project ?: "No Project", style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold))
                            }
                        }
                        items(habits, key = { it.id }) { h ->
                            HabitCard(
                                vm = vm,
                                week = w,
                                h = h,
                                historyWeeks = historyByHabit[h.id].orEmpty(),
                                onEdit = { editing = h.id to HabitDraftRecord(h.name, h.emoji, h.color, h.weeklyTarget, h.projectId) },
                            )
                        }
                    }
                }
            }
        }
    }

    editing?.let { (id, draft) ->
        HabitDialog(vm, id, draft, onDismiss = { editing = null })
    }
}

@Composable
private fun HabitCard(
    vm: MetisViewModel,
    week: HabitWeek,
    h: HabitRow,
    historyWeeks: List<List<Boolean>>,
    onEdit: () -> Unit,
) {
    val colors = Metis.colors
    var menu by remember { mutableStateOf(false) }
    var inTeam by remember { mutableStateOf(false) }
    var canStake by remember { mutableStateOf(false) }
    var staking by remember { mutableStateOf(false) }
    LaunchedEffect(h.projectId) {
        inTeam = h.projectId?.let { p -> vm.core { it.teamOfProject(p) } } != null
        canStake = uniffi.metis_ffi.midnightAvailable() && vm.core { it.midnightSettings().enabled && it.stakeContract() != null }
    }
    if (staking) StakeDialog(vm, h.id, h.name, week.start, onDismiss = { staking = false })
    HabitDotMatrixCard(
        week = week,
        h = h,
        historyWeeks = historyWeeks,
        onToggleDay = { day -> vm.mutate { it.toggleHabitDay(h.id, day) } },
        trailingMenu = {
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "Habit menu", tint = colors.textMuted) }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text("Edit") }, onClick = { menu = false; onEdit() })
                    if (canStake) {
                        DropdownMenuItem(text = { Text("Stake on this habit…") }, onClick = { menu = false; staking = true })
                    }
                    if (inTeam) {
                        DropdownMenuItem(text = { Text("Share this week with the team") }, onClick = {
                            menu = false
                            vm.mutate(success = "Shared “${h.name}” with the team") { it.shareHabitWeek(h.id, week.start) }
                        })
                    }
                    DropdownMenuItem(text = { Text("Best streak: ${h.bestStreak} wk") }, onClick = { menu = false }, enabled = false)
                    DropdownMenuItem(text = { Text("Archive") }, onClick = {
                        menu = false
                        vm.mutate(success = "Archived “${h.name}”", undo = { it.setHabitArchived(h.id, false) }) { it.setHabitArchived(h.id, true) }
                    })
                    DropdownMenuItem(text = { Text("Delete", color = colors.danger) }, onClick = {
                        menu = false
                        vm.mutate(success = "Deleted “${h.name}”") { it.deleteHabit(h.id) }
                    })
                }
            }
        },
    )
}

@Composable
private fun HabitDialog(vm: MetisViewModel, id: Long?, draft: HabitDraftRecord, onDismiss: () -> Unit) {
    val shell by vm.shell.collectAsState()
    var name by remember { mutableStateOf(draft.name) }
    var emoji by remember { mutableStateOf(draft.emoji) }
    var color by remember { mutableStateOf(draft.color) }
    var target by remember { mutableIntStateOf(draft.weeklyTarget) }
    var project by remember { mutableStateOf(draft.projectId) }
    var pickProject by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (id == null) "New habit" else "Edit habit") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(emoji, { emoji = it.take(8) }, label = { Text("Emoji") }, singleLine = true, modifier = Modifier.width(84.dp))
                    Spacer(Modifier.width(8.dp))
                    OutlinedTextField(
                        name, { name = it },
                        label = { Text("Name") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                        modifier = Modifier.weight(1f),
                    )
                }
                Text(if (target >= 7) "Every day" else "$target days a week", style = MaterialTheme.typography.labelLarge)
                val slider = remember { SliderState(target.toFloat(), 5, 1f..7f) }
                Slider(slider, onValueChange = { v ->
                    slider.value = v
                    target = Math.round(v).coerceIn(1, 7)
                })
                Text("Project", style = MaterialTheme.typography.labelLarge)
                val p = shell.projects.firstOrNull { it.id == project }
                TextButton(onClick = { pickProject = true }) { Text(p?.name ?: "No project") }
                Text("Colour", style = MaterialTheme.typography.labelLarge)
                ColorPicker(color) { color = it }
            }
        },
        confirmButton = {
            TextButton(enabled = name.isNotBlank(), onClick = {
                val d = HabitDraftRecord(name.trim(), emoji.trim(), color, target, project)
                if (id == null) vm.mutate { it.addHabit(d) } else vm.mutate { it.updateHabit(id, d) }
                onDismiss()
            }) { Text(if (id == null) "Add" else "Save") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
    if (pickProject) {
        val choices: List<Long?> = listOf<Long?>(null) + shell.projects.filter { !it.isInbox }.map { it.id }
        ChoiceDialog(
            "Project", choices,
            { pid -> shell.projects.firstOrNull { it.id == pid }?.name ?: "No project" },
            project,
            onDismiss = { pickProject = false },
        ) { pid -> project = pid; pickProject = false }
    }
}
