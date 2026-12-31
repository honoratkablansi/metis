package network.midnight.metis.ui.screens

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings as AndroidSettings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.priorityLabel
import network.midnight.metis.ui.theme.ACCENTS
import network.midnight.metis.ui.theme.Appearance
import network.midnight.metis.ui.theme.Metis
import network.midnight.metis.ui.theme.StyleSet
import network.midnight.metis.ui.theme.metisColors
import network.midnight.metis.ui.theme.rgb
import uniffi.metis_ffi.autoReminderChoices
import uniffi.metis_ffi.metisVersion
import java.time.LocalDate

@Composable
fun SettingsScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val settings by vm.settings.collectAsState()
    val shell by vm.shell.collectAsState()
    val s = settings ?: return
    var choice by remember { mutableStateOf("") }
    var confirmClear by remember { mutableStateOf(false) }
    var pendingRestore by remember { mutableStateOf<String?>(null) }

    val exportBackup = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            try {
                val json = vm.core { it.exportBackup() }
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri, "wt")?.use { it.write(json.toByteArray()) } }
                vm.say("Backup saved")
            } catch (e: Exception) {
                vm.say("Backup failed: ${e.message}")
            }
        }
    }
    val restoreBackup = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            pendingRestore = withContext(Dispatchers.IO) { read(context, uri) }
        }
    }
    var backupFolder by remember { mutableStateOf(network.midnight.metis.backup.Backups.folder(context)) }
    val pickFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        runCatching { network.midnight.metis.backup.Backups.setFolder(context, uri) }
            .onSuccess { backupFolder = uri; vm.say("Backups go to the folder you picked") }
            .onFailure { vm.say("Can't use that folder: ${it.message}") }
    }
    val importPlanify = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        scope.launch {
            try {
                val bytes = withContext(Dispatchers.IO) { context.contentResolver.openInputStream(uri)?.use { it.readBytes() } } ?: return@launch
                val name = uri.lastPathSegment?.substringAfterLast('/') ?: "import"
                var summary = ""
                vm.mutate(then = { vm.say("Imported: $summary") }) { summary = it.importFile(name, bytes, false) }
            } catch (e: Exception) {
                vm.say("Import failed: ${e.message}")
            }
        }
    }

    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Settings", nav) }) { padding ->
        LazyColumn(Modifier.padding(padding).fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 48.dp)) {
            item { Header("Appearance") }
            item {
                Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    StyleSet.entries.forEach { set ->
                        StyleSetCard(set, s.styleSet == set.id, Appearance.of(s.appearance)) {
                            vm.updateSettings { it.copy(styleSet = set.id) }
                        }
                    }
                }
            }
            item {
                Toggle("Follow system light/dark", s.systemAppearance) { v -> vm.updateSettings { it.copy(systemAppearance = v) } }
            }
            item {
                Row2("Style", Appearance.of(s.appearance).label) { choice = "appearance" }
            }
            if (s.styleSet == StyleSet.Classic.id) {
                item { Row2("Accent colour", s.accent) { choice = "accent" } }
            }

            item { Header("Browse and home") }
            item { Row2("Views on Browse", s.viewsVisible.joinToString(", ") { viewTitle(it) }.ifEmpty { "None" }) { nav.navigate(network.midnight.metis.ui.Routes.VIEWS) } }
            item { Row2("Home view", homeLabel(s.homeView, shell.projects)) { choice = "home" } }

            item { Header("Tasks") }
            item { Row2("Default priority", priorityLabel(s.defaultPriority)) { choice = "priority" } }
            item { Toggle("Undo after completing", s.completeWithUndo, "Show Undo for a few seconds after you complete a task") { v -> vm.updateSettings { it.copy(completeWithUndo = v) } } }
            item { Row2("New tasks go", if (s.newTasksPosition == "Start") "At the top" else "At the bottom") { choice = "position" } }
            item { Toggle("Smart date recognition", s.smartDateRecognition, "Understand “tomorrow 9am p1 #Project @label” in Quick Add") { v -> vm.updateSettings { it.copy(smartDateRecognition = v) } } }
            item { Row2("Start of the week", s.startWeek) { choice = "week" } }
            item { Row2("Clock", if (s.clockFormat == "H12") "12-hour" else "24-hour") { choice = "clock" } }

            item { Header("Reminders") }
            item {
                Toggle("Automatic reminders", s.automaticRemindersEnabled, "Remind me of tasks with a due time") { v ->
                    vm.updateSettings { it.copy(automaticRemindersEnabled = v) }
                }
            }
            if (s.automaticRemindersEnabled) {
                item { Row2("When", autoReminderChoices().getOrElse(s.automaticReminders) { "" }) { choice = "auto" } }
            }
            item {
                Row2("Notification settings", "Channels, sound, exact alarms") {
                    val intent = Intent(AndroidSettings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(AndroidSettings.EXTRA_APP_PACKAGE, context.packageName)
                    context.startActivity(intent)
                }
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                item {
                    Row2("Exact alarms", "Let reminders ring on the minute") {
                        context.startActivity(Intent(AndroidSettings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.parse("package:${context.packageName}")))
                    }
                }
            }

            item { Header("Productivity") }
            item { Row2("Daily goal", "${s.dailyTaskGoal} tasks") { choice = "daily" } }
            item { Row2("Weekly goal", "${s.weeklyTaskGoal} tasks") { choice = "weekly" } }

            item { Header("Git TODO Sync") }
            item { Row2("Remote Git TODOs", "Auto-pull & push TODO.md · daily at 00:00 by default") { nav.navigate(network.midnight.metis.ui.Routes.GIT_SYNC) } }

            item { Header("Midnight") }
            item { Row2("Notarize", "Prove a task existed by a given time, on Midnight") { nav.navigate(network.midnight.metis.ui.Routes.MIDNIGHT) } }

            item { Header("Backups") }
            item { Toggle("Automatic backups", s.backupAutomatic, "Once a day") { v -> vm.updateSettings { it.copy(backupAutomatic = v) } } }
            item {
                Row2("Backup folder", backupFolder?.let { androidx.documentfile.provider.DocumentFile.fromTreeUri(context, it)?.name } ?: "In the app (private)") { pickFolder.launch(null) }
            }
            item { Row2("Keep", "The newest ${s.backupMaxCount} backups") { choice = "keep" } }
            item {
                Row2("Back up now", "") {
                    scope.launch {
                        val where = withContext(Dispatchers.IO) { runCatching { network.midnight.metis.backup.Backups.backUpNow(context) } }
                        vm.say(where.fold({ "Backup saved to $it" }, { "Backup failed: ${it.message}" }))
                    }
                }
            }
            item { Row2("Export backup", "Save every task, project and habit as a .json file") { exportBackup.launch("metis-backup-${LocalDate.now()}.json") } }
            item { Row2("Restore backup", "Replace everything with a Metis backup (desktop backups work too)") { restoreBackup.launch(arrayOf("application/json", "*/*")) } }
            item { Row2("Import from Planify", "A Planify database or backup; existing tasks are kept") { importPlanify.launch(arrayOf("*/*")) } }

            item { Header("About") }
            item { Row2("Metis", "Version ${metisVersion()} · local-first, no account, no sync") {} }
            item { Row2("Delete everything", "Start again with an empty Inbox", danger = true) { confirmClear = true } }
        }
    }

    when (choice) {
        "appearance" -> ChoiceDialog("Style", Appearance.entries, { it.label }, Appearance.of(s.appearance), { choice = "" }) { a ->
            choice = ""; vm.updateSettings { it.copy(appearance = a.id) }
        }
        "accent" -> ChoiceDialog("Accent colour", ACCENTS.map { it.first }, { it }, s.accent, { choice = "" }) { a ->
            choice = ""; vm.updateSettings { it.copy(accent = a) }
        }
        "priority" -> ChoiceDialog("Default priority", listOf(1, 2, 3, 4), ::priorityLabel, s.defaultPriority, { choice = "" }) { p ->
            choice = ""; vm.updateSettings { it.copy(defaultPriority = p) }
        }
        "position" -> ChoiceDialog("New tasks go", listOf("Start", "End"), { if (it == "Start") "At the top" else "At the bottom" }, s.newTasksPosition, { choice = "" }) { p ->
            choice = ""; vm.updateSettings { it.copy(newTasksPosition = p) }
        }
        "week" -> ChoiceDialog("Start of the week", listOf("Monday", "Sunday"), { it }, s.startWeek, { choice = "" }) { w ->
            choice = ""; vm.updateSettings { it.copy(startWeek = w) }
        }
        "clock" -> ChoiceDialog("Clock", listOf("H24", "H12"), { if (it == "H12") "12-hour" else "24-hour" }, s.clockFormat, { choice = "" }) { c ->
            choice = ""; vm.updateSettings { it.copy(clockFormat = c) }
        }
        "auto" -> {
            val labels = autoReminderChoices()
            ChoiceDialog("Automatic reminders", labels.indices.toList(), { labels[it] }, s.automaticReminders, { choice = "" }) { i ->
                choice = ""; vm.updateSettings { it.copy(automaticReminders = i) }
            }
        }
        "keep" -> ChoiceDialog("Keep", listOf(5, 10, 30, 60, 90), { "The newest $it backups" }, s.backupMaxCount, { choice = "" }) { n ->
            choice = ""; vm.updateSettings { it.copy(backupMaxCount = n) }
        }
        "home" -> {
            val keys = HOME_VIEWS + shell.projects.filter { !it.isInbox }.map { "project:${it.id}" }
            ChoiceDialog("Home view", keys, { homeLabel(it, shell.projects) }, s.homeView, { choice = "" }) { k ->
                choice = ""; vm.updateSettings { it.copy(homeView = k) }
            }
        }
        "daily" -> ChoiceDialog("Daily goal", (1..20).toList(), { "$it tasks" }, s.dailyTaskGoal, { choice = "" }) { n ->
            choice = ""; vm.updateSettings { it.copy(dailyTaskGoal = n) }
        }
        "weekly" -> ChoiceDialog("Weekly goal", (5..100 step 5).toList(), { "$it tasks" }, s.weeklyTaskGoal, { choice = "" }) { n ->
            choice = ""; vm.updateSettings { it.copy(weeklyTaskGoal = n) }
        }
    }
    pendingRestore?.let { json ->
        ConfirmDialog("Restore this backup?", "Every task, project, label and habit on this phone is replaced by the backup's.", "Restore", onDismiss = { pendingRestore = null }) {
            pendingRestore = null
            vm.mutate(success = "Backup restored") { it.importBackup(json) }
        }
    }
    if (confirmClear) {
        ConfirmDialog("Delete everything?", "All tasks, projects, labels and habits are deleted. Export a backup first if you might want them back.", "Delete", onDismiss = { confirmClear = false }) {
            confirmClear = false
            vm.mutate(success = "Everything deleted") { it.clearAll() }
        }
    }
}

/** Views that can be the home view (as on the desktop: every view but Labels). */
val HOME_VIEWS = listOf("inbox", "today", "scheduled", "pinboard", "completed", "tomorrow", "anytime", "unlabeled", "all-items", "habits")

fun viewTitle(view: String) = when (view) {
    "inbox" -> "Inbox"; "today" -> "Today"; "scheduled" -> "Scheduled"; "labels" -> "Labels"; "pinboard" -> "Pinboard"
    "completed" -> "Completed"; "tomorrow" -> "Tomorrow"; "anytime" -> "Anytime"; "unlabeled" -> "Unlabeled"
    "all-items" -> "All Tasks"; "habits" -> "Habits"; else -> view
}

private fun homeLabel(key: String, projects: List<uniffi.metis_ffi.ProjectRecord>): String =
    key.removePrefix("project:").toLongOrNull()?.takeIf { key.startsWith("project:") }
        ?.let { id -> projects.firstOrNull { it.id == id }?.name ?: "A deleted project" }
        ?: viewTitle(key)

private fun read(context: android.content.Context, uri: Uri): String? =
    context.contentResolver.openInputStream(uri)?.use { it.readBytes().decodeToString() }

@Composable
private fun Header(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.titleSmall,
        color = Metis.colors.textMuted,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 24.dp, bottom = 8.dp),
    )
}

@Composable
private fun Row2(title: String, value: String, danger: Boolean = false, onClick: () -> Unit) {
    val colors = Metis.colors
    Column(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 12.dp)) {
        Text(title, style = MaterialTheme.typography.bodyLarge, color = if (danger) colors.danger else colors.text)
        if (value.isNotEmpty()) Text(value, style = MaterialTheme.typography.bodyMedium, color = colors.textMuted)
    }
}

@Composable
private fun Toggle(title: String, value: Boolean, subtitle: String? = null, onChange: (Boolean) -> Unit) {
    val colors = Metis.colors
    Row(
        Modifier.fillMaxWidth().clickable { onChange(!value) }.padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            if (subtitle != null) Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = colors.textMuted)
        }
        Switch(value, onChange)
    }
}

/** A style set with a swatch preview, like the desktop's Appearance page. */
@Composable
private fun StyleSetCard(set: StyleSet, selected: Boolean, appearance: Appearance, onClick: () -> Unit) {
    val colors = Metis.colors
    val preview = metisColors(set, if (appearance == Appearance.Light) Appearance.Light else Appearance.Dark, "Blue")
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(if (selected) colors.selected else colors.panel)
            .border(1.dp, if (selected) colors.accent else colors.borderVariant, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected, onClick)
        Spacer(Modifier.width(4.dp))
        Column(Modifier.weight(1f)) {
            Text(set.label, style = MaterialTheme.typography.bodyLarge)
            Text(set.description, style = MaterialTheme.typography.bodySmall, color = colors.textMuted)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            listOf(preview.background, preview.tile, preview.text, preview.accent).forEach { c ->
                Spacer(Modifier.size(16.dp).clip(CircleShape).background(c).border(1.dp, colors.border, CircleShape))
            }
        }
    }
}
