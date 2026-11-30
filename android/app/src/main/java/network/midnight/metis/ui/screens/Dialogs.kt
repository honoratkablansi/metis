package network.midnight.metis.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import network.midnight.metis.ui.ColorDot
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.ITEM_COLORS
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.ProjectRecord
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneOffset

@Composable
fun TextPromptDialog(
    title: String,
    label: String,
    initial: String,
    confirm: String,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
    var text by remember { mutableStateOf(initial) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            OutlinedTextField(
                text, { text = it },
                label = { Text(label) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                modifier = Modifier.fillMaxWidth().focusRequester(focus),
            )
        },
        confirmButton = { TextButton(onClick = { onConfirm(text.trim()) }, enabled = text.isNotBlank()) { Text(confirm) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
fun ConfirmDialog(title: String, body: String, confirm: String, onDismiss: () -> Unit, onConfirm: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = { Text(body) },
        confirmButton = { TextButton(onClick = onConfirm) { Text(confirm, color = Metis.colors.danger) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** The colour swatches offered for projects, labels and habits. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ColorPicker(selected: String, onSelect: (String) -> Unit) {
    val colors = Metis.colors
    FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        ITEM_COLORS.forEach { (name, _) ->
            Box(
                Modifier
                    .size(34.dp)
                    .clip(CircleShape)
                    .border(if (name == selected) 2.dp else 0.dp, colors.text, CircleShape)
                    .clickable { onSelect(name) },
                contentAlignment = Alignment.Center,
            ) {
                ColorDot(name, size = 24.dp)
                if (name == selected) Icon(Icons.Filled.Check, name, Modifier.size(14.dp), tint = colors.background)
            }
        }
    }
}

/** New project (when [project] is null) or edit one. */
@Composable
fun ProjectDialog(
    vm: MetisViewModel,
    project: ProjectRecord?,
    onDismiss: () -> Unit,
    onCreated: (Long) -> Unit = {},
    parentId: Long? = null,
) {
    val shell by vm.shell.collectAsState()
    var parent by remember { mutableStateOf(project?.parentId ?: parentId) }
    var pickParent by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf(project?.name.orEmpty()) }
    var emoji by remember { mutableStateOf(project?.emoji.orEmpty()) }
    var color by remember { mutableStateOf(project?.color ?: "blue") }
    var description by remember { mutableStateOf(project?.description.orEmpty()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (project == null) "New project" else "Edit project") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        emoji, { emoji = it.take(8) },
                        label = { Text("Emoji") },
                        singleLine = true,
                        modifier = Modifier.width(84.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    OutlinedTextField(
                        name, { name = it },
                        label = { Text("Name") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words),
                        modifier = Modifier.weight(1f).focusRequester(focus),
                    )
                }
                if (project != null) {
                    OutlinedTextField(description, { description = it }, label = { Text("Description") }, modifier = Modifier.fillMaxWidth())
                }
                Text("Colour", style = MaterialTheme.typography.labelLarge)
                ColorPicker(color) { color = it }
                Text("Inside", style = MaterialTheme.typography.labelLarge)
                TextButton(onClick = { pickParent = true }) {
                    Text(shell.projects.firstOrNull { it.id == parent }?.name ?: "No parent (top level)")
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = name.isNotBlank(),
                onClick = {
                    if (project == null) {
                        var created = 0L
                        vm.mutate(then = { onCreated(created) }) { created = it.addProject(name.trim(), emoji.trim(), color, parent) }
                    } else {
                        vm.mutate {
                            it.updateProject(project.id, name.trim(), emoji.trim(), color, description.trim())
                            if (parent != project.parentId) it.setProjectParent(project.id, parent)
                        }
                    }
                    onDismiss()
                },
            ) { Text(if (project == null) "Add" else "Save") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
    if (pickParent) {
        // Not the project itself, nor one of its sub-projects.
        fun inside(id: Long?): Boolean {
            var cur = id
            while (cur != null) {
                if (cur == project?.id) return true
                cur = shell.projects.firstOrNull { it.id == cur }?.parentId
            }
            return false
        }
        val choices: List<Long?> = listOf<Long?>(null) + shell.projects.filter { !it.isInbox && !inside(it.id) }.map { it.id }
        ChoiceDialog(
            "Inside", choices,
            { id -> shell.projects.firstOrNull { it.id == id }?.name ?: "No parent (top level)" },
            parent,
            onDismiss = { pickParent = false },
        ) { id -> parent = id; pickParent = false }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DatePickDialog(initial: LocalDate?, onDismiss: () -> Unit, onPick: (LocalDate?) -> Unit) {
    val state = rememberDatePickerState(
        initialSelectedDateMillis = (initial ?: LocalDate.now()).atStartOfDay().toInstant(ZoneOffset.UTC).toEpochMilli(),
    )
    DatePickerDialog(
        onDismissRequest = onDismiss,
        confirmButton = {
            TextButton(onClick = {
                onPick(state.selectedDateMillis?.let { Instant.ofEpochMilli(it).atZone(ZoneOffset.UTC).toLocalDate() })
            }) { Text("OK") }
        },
        dismissButton = {
            Row {
                if (initial != null) TextButton(onClick = { onPick(null) }) { Text("Clear") }
                TextButton(onClick = onDismiss) { Text("Cancel") }
            }
        },
    ) { DatePicker(state) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TimePickDialog(initial: LocalTime?, is24h: Boolean, onDismiss: () -> Unit, onPick: (LocalTime?) -> Unit) {
    val t = initial ?: LocalTime.of(9, 0)
    val state = rememberTimePickerState(t.hour, t.minute, is24h)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Time") },
        text = { Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) { TimePicker(state) } },
        confirmButton = { TextButton(onClick = { onPick(LocalTime.of(state.hour, state.minute)) }) { Text("OK") } },
        dismissButton = {
            Row {
                if (initial != null) TextButton(onClick = { onPick(null) }) { Text("Clear") }
                TextButton(onClick = onDismiss) { Text("Cancel") }
            }
        },
    )
}

/** Pick one of a list of choices. */
@Composable
fun <T> ChoiceDialog(title: String, choices: List<T>, label: (T) -> String, selected: T?, onDismiss: () -> Unit, onPick: (T) -> Unit) {
    val colors = Metis.colors
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                choices.forEach { c ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(MaterialTheme.shapes.small)
                            .background(if (c == selected) colors.selected else colors.elevated.copy(alpha = 0f))
                            .clickable { onPick(c) }
                            .padding(horizontal = 12.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(label(c), modifier = Modifier.weight(1f))
                        if (c == selected) Icon(Icons.Filled.Check, null, tint = colors.accent)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}

@Composable
fun Gap(h: Int = 8) = Spacer(Modifier.height(h.dp))
