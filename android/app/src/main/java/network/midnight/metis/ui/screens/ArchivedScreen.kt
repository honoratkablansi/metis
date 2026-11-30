package network.midnight.metis.ui.screens

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.ui.ColorDot
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.ProjectRecord

/** Archived projects: bring one back, or delete it for good. */
@Composable
fun ArchivedScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    var archived by remember { mutableStateOf<List<ProjectRecord>>(emptyList()) }
    var deleting by remember { mutableStateOf<ProjectRecord?>(null) }
    LaunchedEffect(rev) { archived = vm.core { c -> c.projects(true).filter { it.isArchived } } }
    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Archived projects", nav) }) { padding ->
        if (archived.isEmpty()) {
            EmptyState("history", "No archived projects", "Archive a project from its ⋮ menu to tidy Browse without deleting it.", Modifier.padding(padding))
            return@Scaffold
        }
        LazyColumn(Modifier.padding(padding).fillMaxSize()) {
            items(archived, key = { it.id }) { p ->
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (p.emoji.isNotEmpty()) Text(p.emoji) else ColorDot(p.color)
                    Spacer(Modifier.width(12.dp))
                    Text(p.name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                    TextButton(onClick = { vm.mutate(success = "“${p.name}” is back") { it.setProjectArchived(p.id, false) } }) { Text("Unarchive") }
                    TextButton(onClick = { deleting = p }) { Text("Delete", color = colors.danger) }
                }
            }
        }
    }
    deleting?.let { p ->
        ConfirmDialog("Delete “${p.name}”?", "Its tasks and sections are deleted too. This can't be undone.", "Delete", onDismiss = { deleting = null }) {
            deleting = null
            vm.mutate(success = "Project deleted") { it.deleteProject(p.id) }
        }
    }
}
