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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.delay
import network.midnight.metis.reminders.stamp
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.PropertyTile
import network.midnight.metis.ui.QuickAddContext
import network.midnight.metis.ui.Routes
import network.midnight.metis.ui.TaskCheckbox
import network.midnight.metis.ui.priorityLabel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.TaskDetail
import uniffi.metis_ffi.TaskEdit
import uniffi.metis_ffi.TaskRecord
import java.time.LocalDateTime

private fun TaskRecord.toEdit() = TaskEdit(
    id = id, content = content, description = description, priority = priority,
    due = due, dueTime = dueTime, deadline = deadline, pinned = pinned,
    projectId = projectId, sectionId = sectionId, labelIds = labelIds,
)

private enum class Picker { None, Project, Date, Time, Priority, Labels, Reminder, Deadline }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TaskDetailScreen(
    vm: MetisViewModel,
    nav: NavHostController,
    id: Long,
    clock: String,
    /** Shown in the wide-screen pane: Back closes the pane instead. */
    onClose: (() -> Unit)? = null,
) {
    val openTask = network.midnight.metis.ui.LocalOpenTask.current
    val close: () -> Unit = onClose ?: { nav.popBackStack() }
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    val shell by vm.shell.collectAsState()
    var detail by remember { mutableStateOf<TaskDetail?>(null) }
    var loaded by remember { mutableStateOf(false) }
    val titleState = androidx.compose.foundation.text.input.rememberTextFieldState()
    val title = titleState.text.toString()
    var description by remember { mutableStateOf("") }
    var picker by remember { mutableStateOf(Picker.None) }
    var menu by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf(false) }
    val context = androidx.compose.ui.platform.LocalContext.current
    val attach = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri != null) {
            // Keep read access across restarts; the file itself isn't copied.
            runCatching { context.contentResolver.takePersistableUriPermission(uri, android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION) }
            vm.mutate(success = "File attached") { it.addAttachment(id, uri.toString()) }
        }
    }

    LaunchedEffect(id, rev) {
        val d = vm.core { it.task(id) }
        if (!loaded && d != null) {
            titleState.setTextAndPlaceCursorAtEnd(d.task.content)
            description = d.task.description
        }
        detail = d
        loaded = true
    }

    fun save(transform: (TaskEdit) -> TaskEdit) {
        val d = detail ?: return
        val edit = transform(d.task.toEdit().copy(content = title.ifBlank { d.task.content }, description = description))
        vm.mutate { it.updateTask(edit) }
    }

    // Title and description save as you type, after a short pause.
    LaunchedEffect(title, description) {
        val d = detail ?: return@LaunchedEffect
        if (title == d.task.content && description == d.task.description) return@LaunchedEffect
        if (title.isBlank()) return@LaunchedEffect
        delay(500)
        save { it }
    }

    val d = detail
    Scaffold(
        containerColor = colors.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.background),
                navigationIcon = {
                    IconButton(onClick = close) {
                        if (onClose != null) Icon(Icons.Filled.Close, "Close") else Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back")
                    }
                },
                title = {},
                actions = {
                    if (d != null) {
                        IconButton(onClick = { save { it.copy(pinned = !d.task.pinned) } }) {
                            Icon(if (d.task.pinned) Icons.Filled.PushPin else Icons.Outlined.PushPin, if (d.task.pinned) "Unpin" else "Pin")
                        }
                        Box {
                            IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "More") }
                            DropdownMenu(menu, onDismissRequest = { menu = false }) {
                                DropdownMenuItem(text = { Text(if (d.task.checked) "Mark as not done" else "Complete") }, onClick = {
                                    menu = false
                                    vm.toggleChecked(d.task.id, !d.task.checked, d.task.content)
                                })
                                DropdownMenuItem(text = { Text("Go to project") }, onClick = { menu = false; nav.navigate(Routes.project(d.task.projectId)) })
                                DropdownMenuItem(text = { Text("Delete", color = colors.danger) }, onClick = { menu = false; confirmDelete = true })
                            }
                        }
                    }
                },
            )
        },
    ) { padding ->
        if (d == null) {
            if (loaded) EmptyState("circle-check", "This task is gone", "It was deleted.", Modifier.padding(padding))
            return@Scaffold
        }
        val t = d.task
        Column(
            Modifier
                .padding(padding)
                .fillMaxSize()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            d.parentContent?.let { parent ->
                Text(
                    "Sub-task of “$parent”",
                    style = MaterialTheme.typography.labelLarge,
                    color = colors.textMuted,
                    modifier = Modifier.clickable { t.parentId?.let { openTask(it) } },
                )
            }
            SectionTitle("Title")
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(colors.elevated)
                    .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp))
                    .padding(end = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TaskCheckbox(t.checked, t.priority, { vm.toggleChecked(t.id, !t.checked, t.content) }, label = t.content)
                BasicTextField(
                    state = titleState,
                    lineLimits = androidx.compose.foundation.text.input.TextFieldLineLimits.SingleLine,
                    textStyle = MaterialTheme.typography.titleMedium.copy(color = colors.text),
                    cursorBrush = SolidColor(colors.accent),
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Done),
                    modifier = Modifier.weight(1f).padding(vertical = 14.dp),
                )
            }

            SectionTitle("Properties")
            val project = shell.projects.firstOrNull { it.id == t.projectId }
            val rows = listOf(
                Triple("folder", "Project", (project?.let { (if (it.emoji.isNotEmpty()) it.emoji + " " else "") + it.name } ?: t.projectName) + (d.sectionName?.let { " › $it" } ?: "")) to Picker.Project,
                Triple("calendar", "Date", Dates.due(t.due, null, clock) ?: "No date") to Picker.Date,
                Triple("clock", "Time", Dates.time(t.dueTime)?.let { Dates.formatTime(it, clock) } ?: if (t.due == null) "Pick a date first" else "No time") to Picker.Time,
                Triple("flag", "Priority", priorityLabel(t.priority)) to Picker.Priority,
                Triple("tag", "Labels", t.labelNames.joinToString(", ").ifEmpty { "No labels" }) to Picker.Labels,
                Triple("alarm-clock", "Reminders", if (d.reminders.isEmpty()) "Add reminder" else "${d.reminders.size} reminder${if (d.reminders.size == 1) "" else "s"}") to Picker.Reminder,
                Triple("calendar-clock", "Deadline", Dates.date(t.deadline)?.let { Dates.relative(it) } ?: "No deadline") to Picker.Deadline,
            )
            rows.chunked(2).forEach { pair ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    pair.forEach { (info, p) ->
                        PropertyTile(info.first, info.second, info.third, onClick = {
                            if (p == Picker.Time && t.due == null) vm.say("Pick a date first") else picker = p
                        }, modifier = Modifier.weight(1f))
                    }
                    if (pair.size == 1) Spacer(Modifier.weight(1f))
                }
            }
            if (d.reminders.isNotEmpty()) {
                d.reminders.forEach { r ->
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth().padding(start = 4.dp)) {
                        Text(
                            "⏰ " + Dates.dateTime(r.remindAt, clock) + if (r.fired) " · shown" else "",
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (r.fired) colors.textMuted else colors.text,
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(onClick = { vm.mutate { it.deleteReminder(r.id) } }) { Icon(Icons.Filled.Close, "Remove reminder", tint = colors.textMuted) }
                    }
                }
            }

            Row(verticalAlignment = Alignment.CenterVertically) {
                SectionTitle("Attachments", Modifier.weight(1f))
                IconButton(onClick = { attach.launch(arrayOf("*/*")) }) { Icon(Icons.Filled.Add, "Attach a file") }
            }
            if (d.attachments.isEmpty()) {
                Text("No files", color = colors.textMuted, style = MaterialTheme.typography.bodyMedium)
            }
            d.attachments.forEach { a ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(colors.elevated)
                        .border(1.dp, colors.borderVariant, RoundedCornerShape(12.dp))
                        .clickable { openAttachment(context, a.path, vm) }
                        .padding(start = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    network.midnight.metis.ui.MetisIcon("file", null, size = 18.dp, tint = colors.textMuted)
                    Spacer(Modifier.width(10.dp))
                    Text(attachmentName(context, a.path), style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f), maxLines = 1)
                    IconButton(onClick = { vm.mutate { it.deleteAttachment(a.id) } }) { Icon(Icons.Filled.Close, "Remove attachment", tint = colors.textMuted) }
                }
            }

            GitTaskSection(vm, t.id)
            TeamTaskSection(vm, t.id)
            NotarizeSection(vm, t.id, t.content)

            SectionTitle("Description")
            OutlinedTextField(
                description, { description = it },
                placeholder = { Text("Add a description…") },
                modifier = Modifier.fillMaxWidth(),
                minLines = 3,
                shape = RoundedCornerShape(14.dp),
            )

            if (t.parentId == null) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    SectionTitle("Sub-tasks", Modifier.weight(1f))
                    IconButton(onClick = { vm.openQuickAdd(QuickAddContext(parentId = t.id, projectId = t.projectId)) }) {
                        Icon(Icons.Filled.Add, "Add sub-task")
                    }
                }
                d.subtasks.forEach { sub ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(colors.elevated)
                            .border(1.dp, colors.borderVariant, RoundedCornerShape(12.dp))
                            .clickable { openTask(sub.id) },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        TaskCheckbox(sub.checked, sub.priority, { vm.toggleChecked(sub.id, !sub.checked, sub.content) }, label = sub.content)
                        Text(sub.content, style = MaterialTheme.typography.bodyLarge, color = if (sub.checked) colors.textMuted else colors.text, modifier = Modifier.weight(1f).padding(end = 12.dp))
                    }
                }
                if (d.subtasks.isEmpty()) {
                    Text("No sub-tasks", color = colors.textMuted, style = MaterialTheme.typography.bodyMedium)
                }
            }
            Text(
                "Added ${t.addedAt.take(10)}" + (t.completedAt?.let { " · completed ${it.take(10)}" } ?: ""),
                style = MaterialTheme.typography.labelMedium,
                color = colors.textMuted,
                modifier = Modifier.padding(top = 12.dp, bottom = 32.dp),
            )
        }

        when (picker) {
            Picker.None -> Unit
            Picker.Date -> DatePickDialog(Dates.date(t.due), onDismiss = { picker = Picker.None }) { date ->
                picker = Picker.None
                save { it.copy(due = date?.let(Dates::iso), dueTime = if (date == null) null else it.dueTime) }
            }
            Picker.Time -> TimePickDialog(Dates.time(t.dueTime), clock != "H12", onDismiss = { picker = Picker.None }) { time ->
                picker = Picker.None
                save { it.copy(dueTime = time?.let(Dates::hhmm)) }
            }
            Picker.Deadline -> DatePickDialog(Dates.date(t.deadline), onDismiss = { picker = Picker.None }) { date ->
                picker = Picker.None
                save { it.copy(deadline = date?.let(Dates::iso)) }
            }
            Picker.Priority -> ChoiceDialog("Priority", listOf(1, 2, 3, 4), ::priorityLabel, t.priority, onDismiss = { picker = Picker.None }) { p ->
                picker = Picker.None
                save { it.copy(priority = p) }
            }
            Picker.Project -> ProjectSectionDialog(vm, t.projectId, t.sectionId, onDismiss = { picker = Picker.None }) { pid, sid ->
                picker = Picker.None
                save { it.copy(projectId = pid, sectionId = sid) }
            }
            Picker.Labels -> LabelsPickDialog(vm, t.labelIds, onDismiss = { picker = Picker.None }) { ids ->
                picker = Picker.None
                save { it.copy(labelIds = ids) }
            }
            Picker.Reminder -> ReminderDialog(t, onDismiss = { picker = Picker.None }) { at ->
                picker = Picker.None
                vm.mutate(success = "Reminder added") { it.addReminder(t.id, at.stamp()) }
            }
        }
    }

    if (confirmDelete && d != null) {
        ConfirmDialog("Delete “${d.task.content}”?", "Its sub-tasks and reminders are deleted too.", "Delete", onDismiss = { confirmDelete = false }) {
            confirmDelete = false
            vm.deleteTask(d.task.id, d.task.content)
            close()
        }
    }
}

/** The file's display name: from the provider for `content://`, else the path's last part. */
private fun attachmentName(context: android.content.Context, path: String): String {
    if (path.startsWith("content://")) {
        runCatching {
            context.contentResolver.query(android.net.Uri.parse(path), arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) return c.getString(0)
            }
        }
    }
    return path.substringAfterLast('/').substringAfterLast('\\').ifEmpty { path }
}

private fun openAttachment(context: android.content.Context, path: String, vm: MetisViewModel) {
    if (!path.startsWith("content://")) {
        vm.say("That file is on another device ($path)")
        return
    }
    val intent = android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(path))
        .addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION or android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
        context.startActivity(intent)
    } catch (e: Exception) {
        vm.say("No app can open this file")
    }
}

@Composable
private fun SectionTitle(text: String, modifier: Modifier = Modifier) {
    Text(text, style = MaterialTheme.typography.titleMedium, modifier = modifier.padding(top = 6.dp))
}

/** Pick a project and, optionally, one of its sections. */
@Composable
fun ProjectSectionDialog(vm: MetisViewModel, projectId: Long, sectionId: Long?, onDismiss: () -> Unit, onPick: (Long, Long?) -> Unit) {
    val colors = Metis.colors
    val shell by vm.shell.collectAsState()
    var sections by remember { mutableStateOf<Map<Long, List<uniffi.metis_ffi.SectionRecord>>>(emptyMap()) }
    LaunchedEffect(shell.projects) {
        sections = vm.core { c -> shell.projects.associate { it.id to c.sections(it.id) } }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Move to") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                shell.projects.forEach { p ->
                    val here = p.id == projectId && sectionId == null
                    Text(
                        (if (p.emoji.isNotEmpty()) p.emoji + " " else "") + p.name,
                        style = MaterialTheme.typography.bodyLarge,
                        color = if (here) colors.accent else colors.text,
                        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { onPick(p.id, null) }.padding(10.dp),
                    )
                    sections[p.id].orEmpty().forEach { s ->
                        val sel = p.id == projectId && s.id == sectionId
                        Text(
                            "› " + s.name,
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (sel) colors.accent else colors.textMuted,
                            modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { onPick(p.id, s.id) }.padding(start = 28.dp, top = 8.dp, bottom = 8.dp),
                        )
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}

/** Tick labels; type a name to make a new one. */
@Composable
fun LabelsPickDialog(vm: MetisViewModel, selected: List<Long>, onDismiss: () -> Unit, onPick: (List<Long>) -> Unit) {
    val shell by vm.shell.collectAsState()
    var chosen by remember { mutableStateOf(selected.toSet()) }
    var newLabel by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Labels") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                shell.labels.forEach { l ->
                    Row(
                        Modifier.fillMaxWidth().clickable { chosen = if (l.id in chosen) chosen - l.id else chosen + l.id },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(l.id in chosen, { chosen = if (it) chosen + l.id else chosen - l.id })
                        network.midnight.metis.ui.ColorDot(l.color)
                        Spacer(Modifier.width(8.dp))
                        Text(l.name)
                    }
                }
                OutlinedTextField(
                    newLabel, { newLabel = it },
                    label = { Text("New label") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = {
                        val name = newLabel.trim()
                        if (name.isNotEmpty()) {
                            var created = 0L
                            vm.mutate(then = { chosen = chosen + created }) { created = it.addLabel(name) }
                            newLabel = ""
                        }
                    }),
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                )
            }
        },
        confirmButton = { TextButton(onClick = { onPick(chosen.toList()) }) { Text("Done") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Quick reminder choices, plus a custom date and time. */
@Composable
fun ReminderDialog(task: TaskRecord, onDismiss: () -> Unit, onPick: (LocalDateTime) -> Unit) {
    val now = LocalDateTime.now().withSecond(0).withNano(0)
    val due = Dates.date(task.due)?.let { d -> Dates.time(task.dueTime)?.let { d.atTime(it) } }
    val choices = buildList {
        if (due != null && due.isAfter(now)) {
            add("At due time" to due)
            if (due.minusMinutes(30).isAfter(now)) add("30 minutes before" to due.minusMinutes(30))
            if (due.minusHours(1).isAfter(now)) add("1 hour before" to due.minusHours(1))
        }
        add("In 1 hour" to now.plusHours(1))
        add("This evening (18:00)" to now.toLocalDate().atTime(18, 0).let { if (it.isAfter(now)) it else it.plusDays(1) })
        add("Tomorrow morning (09:00)" to now.toLocalDate().plusDays(1).atTime(9, 0))
    }
    var custom by remember { mutableStateOf(false) }
    var customDate by remember { mutableStateOf<java.time.LocalDate?>(null) }
    if (custom) {
        val date = customDate
        if (date == null) {
            DatePickDialog(Dates.today(), onDismiss = onDismiss) { d -> if (d == null) onDismiss() else customDate = d }
        } else {
            TimePickDialog(null, true, onDismiss = onDismiss) { t -> onPick(date.atTime(t ?: java.time.LocalTime.of(9, 0))) }
        }
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add reminder") },
        text = {
            Column {
                choices.forEach { (label, at) ->
                    Text(label, modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { onPick(at) }.padding(12.dp))
                }
                Text("Pick date and time…", modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { custom = true }.padding(12.dp))
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
