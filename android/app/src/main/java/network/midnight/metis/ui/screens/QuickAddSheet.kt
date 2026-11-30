package network.midnight.metis.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.text.input.rememberTextFieldState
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.QuickAddContext
import network.midnight.metis.ui.priorityLabel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.QuickAddRequest
import uniffi.metis_ffi.parseQuickAdd
import java.time.LocalDate
import java.time.LocalTime

/**
 * Quick Add, as a bottom sheet over the keyboard. The text is parsed as you
 * type (`Pay rent friday 9am p2 #Home @bills`); the chips show what was
 * understood, and anything set with the chips wins over the text.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun QuickAddSheet(vm: MetisViewModel, ctx: QuickAddContext, onDismiss: () -> Unit) {
    val colors = Metis.colors
    val shell by vm.shell.collectAsState()
    val settings by vm.settings.collectAsState()
    val smart = settings?.smartDateRecognition ?: true
    val clock = settings?.clockFormat ?: "H24"
    val sheet = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))
    val textState = rememberTextFieldState(ctx.text)
    val descriptionState = rememberTextFieldState()
    val text = textState.text.toString()
    val description = descriptionState.text.toString()
    var due by remember { mutableStateOf<LocalDate?>(null) }
    var time by remember { mutableStateOf<LocalTime?>(null) }
    var priority by remember { mutableStateOf<Int?>(null) }
    var labels by remember { mutableStateOf<List<Long>>(emptyList()) }
    var pinned by remember { mutableStateOf(false) }
    var projectId by remember { mutableStateOf(ctx.projectId) }
    var sectionId by remember { mutableStateOf(ctx.sectionId) }
    var picker by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }

    val parsed = remember(text, smart) { parseQuickAdd(text, smart) }
    val parsedProject = parsed.project?.let { name -> shell.projects.firstOrNull { it.name.equals(name, ignoreCase = true) } }
    val targetProject = if (ctx.parentId == null) parsedProject ?: shell.projects.firstOrNull { it.id == (projectId ?: shell.inboxId) } else null
    val effectiveDue = due ?: Dates.date(parsed.due) ?: when (ctx.view) {
        "today" -> Dates.today()
        "tomorrow" -> Dates.today().plusDays(1)
        else -> null
    }
    val effectiveTime = time ?: Dates.time(parsed.dueTime)
    val effectivePriority = priority ?: parsed.priority ?: settings?.defaultPriority ?: 4

    fun submit(keepOpen: Boolean) {
        if (parsed.content.isBlank()) return
        val req = QuickAddRequest(
            text = text,
            description = description,
            projectId = projectId,
            sectionId = sectionId,
            parentId = ctx.parentId,
            view = ctx.view,
            labelId = ctx.labelId,
            priority = priority,
            due = due?.let(Dates::iso),
            dueTime = time?.let(Dates::hhmm),
            deadline = null,
            pinned = pinned,
            labelIds = labels,
            reminderAt = null,
        )
        vm.mutate(success = "Added “${parsed.content.trim()}”") { it.quickAdd(req) }
        if (keepOpen) {
            textState.clearText()
            descriptionState.clearText()
        } else {
            onDismiss()
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheet,
        containerColor = colors.panel,
        shape = RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp),
    ) {
        Column(Modifier.navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 12.dp)) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(colors.elevated)
                    .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp))
                    .padding(horizontal = 14.dp, vertical = 12.dp),
            ) {
                BasicTextField(
                    state = textState,
                    textStyle = MaterialTheme.typography.titleMedium.copy(color = colors.text),
                    cursorBrush = SolidColor(colors.accent),
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences, imeAction = ImeAction.Send),
                    onKeyboardAction = { submit(keepOpen = false) },
                    lineLimits = TextFieldLineLimits.SingleLine,
                    decorator = { inner ->
                        if (text.isEmpty()) Text(if (ctx.parentId != null) "Sub-task name" else "Task name, e.g. Pay rent friday 9am p2", color = colors.textPlaceholder, style = MaterialTheme.typography.titleMedium)
                        inner()
                    },
                    modifier = Modifier.fillMaxWidth().focusRequester(focus).testTag("quickAddText"),
                )
                Spacer(Modifier.size(8.dp))
                BasicTextField(
                    state = descriptionState,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = colors.text),
                    cursorBrush = SolidColor(colors.accent),
                    decorator = { inner ->
                        if (description.isEmpty()) Text("Add a description…", color = colors.textPlaceholder, style = MaterialTheme.typography.bodyMedium)
                        inner()
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.size(12.dp))
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val dateText = effectiveDue?.let { d ->
                        Dates.relative(d) + (effectiveTime?.let { ", " + Dates.formatTime(it, clock) } ?: "")
                    } ?: "Date"
                    Chip("calendar", dateText, active = effectiveDue != null) { picker = "date" }
                    if (effectiveDue != null) Chip("clock", effectiveTime?.let { Dates.formatTime(it, clock) } ?: "Time", active = effectiveTime != null) { picker = "time" }
                    Chip("flag", if (effectivePriority in 1..3) "P$effectivePriority" else "Priority", active = effectivePriority in 1..3) { picker = "priority" }
                    val labelNames = shell.labels.filter { it.id in labels }.map { it.name } + parsed.labels
                    Chip("tag", if (labelNames.isEmpty()) "Labels" else labelNames.joinToString(", "), active = labelNames.isNotEmpty()) { picker = "labels" }
                    Row(
                        Modifier.clip(CircleShape).clickable { pinned = !pinned }.padding(6.dp),
                    ) {
                        Icon(if (pinned) Icons.Filled.PushPin else Icons.Outlined.PushPin, if (pinned) "Unpin" else "Pin", tint = if (pinned) colors.text else colors.textMuted, modifier = Modifier.size(18.dp))
                    }
                }
            }
            Row(Modifier.fillMaxWidth().padding(top = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Row(
                    Modifier.weight(1f).clip(RoundedCornerShape(8.dp)).clickable(enabled = ctx.parentId == null) { picker = "project" }.padding(vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    MetisIcon(if (targetProject?.isInbox == true) "inbox" else "folder", null, size = 18.dp, tint = colors.textMuted)
                    Spacer(Modifier.width(6.dp))
                    Text(
                        when {
                            ctx.parentId != null -> "Sub-task"
                            targetProject != null -> (if (targetProject.emoji.isNotEmpty()) targetProject.emoji + " " else "") + targetProject.name
                            else -> "Inbox"
                        },
                        style = MaterialTheme.typography.labelLarge,
                        color = colors.textMuted,
                    )
                }
                IconButton(
                    onClick = { submit(keepOpen = false) },
                    enabled = parsed.content.isNotBlank(),
                    modifier = Modifier.clip(RoundedCornerShape(10.dp)).background(if (parsed.content.isNotBlank()) colors.accent else colors.border).size(40.dp),
                ) {
                    Icon(Icons.AutoMirrored.Filled.Send, "Add task", tint = colors.onAccent)
                }
            }
        }
    }

    when (picker) {
        "date" -> DatePickDialog(effectiveDue, onDismiss = { picker = "" }) { d -> picker = ""; due = d; if (d == null) time = null }
        "time" -> TimePickDialog(effectiveTime, clock != "H12", onDismiss = { picker = "" }) { t -> picker = ""; time = t }
        "priority" -> ChoiceDialog("Priority", listOf(1, 2, 3, 4), ::priorityLabel, effectivePriority, onDismiss = { picker = "" }) { p -> picker = ""; priority = p }
        "labels" -> LabelsPickDialog(vm, labels, onDismiss = { picker = "" }) { ids -> picker = ""; labels = ids }
        "project" -> ProjectSectionDialog(vm, projectId ?: shell.inboxId, sectionId, onDismiss = { picker = "" }) { pid, sid ->
            picker = ""; projectId = pid; sectionId = sid
        }
    }
}

@Composable
private fun Chip(icon: String, label: String, active: Boolean, onClick: () -> Unit) {
    val colors = Metis.colors
    Row(
        Modifier
            .clip(RoundedCornerShape(8.dp))
            .background(if (active) colors.selected else colors.panel)
            .border(1.dp, if (active) colors.accent.copy(alpha = 0.4f) else colors.borderVariant, RoundedCornerShape(8.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MetisIcon(icon, null, size = 16.dp, tint = if (active) colors.text else colors.textMuted)
        Spacer(Modifier.width(6.dp))
        Text(label, style = MaterialTheme.typography.labelLarge, color = if (active) colors.text else colors.textMuted, maxLines = 1)
    }
}
