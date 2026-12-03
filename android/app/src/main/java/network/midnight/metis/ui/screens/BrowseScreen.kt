package network.midnight.metis.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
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
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.R
import network.midnight.metis.ui.ColorDot
import network.midnight.metis.ui.ListPadding
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.Routes
import network.midnight.metis.ui.goTop
import network.midnight.metis.ui.theme.Metis
import network.midnight.metis.ui.viewIcon
import uniffi.metis_ffi.StatsRecord


@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BrowseScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val shell by vm.shell.collectAsState()
    val settings by vm.settings.collectAsState()
    val rev by vm.revision.collectAsState()
    val tiles = settings?.viewsVisible.orEmpty()
    val more = ALL_VIEWS.filter { it !in tiles }
    var archivedCount by remember { mutableStateOf(0) }
    LaunchedEffect(rev) { archivedCount = vm.core { c -> c.projects(true).count { it.isArchived } } }
    var newProject by remember { mutableStateOf(false) }
    var stats by remember { mutableStateOf<StatsRecord?>(null) }
    LaunchedEffect(rev) { stats = vm.core { it.stats(7) } }

    Scaffold(
        containerColor = colors.background,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.background),
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(painterResource(R.drawable.ic_metis_symbol), null, Modifier.size(34.dp), tint = colors.text)
                        Spacer(Modifier.width(10.dp))
                        Text("Metis", style = MaterialTheme.typography.headlineSmall)
                    }
                },
                actions = {
                    IconButton(onClick = { nav.navigate(Routes.SEARCH) }) { MetisIcon("search", "Search") }
                    IconButton(onClick = { nav.navigate(Routes.SETTINGS) }) { MetisIcon("settings", "Settings") }
                },
            )
        },
    ) { padding ->
        LazyColumn(Modifier.padding(padding).fillMaxSize(), contentPadding = ListPadding) {
            item {
                Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    tiles.chunked(2).forEach { row ->
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            row.forEach { view ->
                                val count = shell.counts[view]?.count ?: 0
                                val title = shell.counts[view]?.title ?: view
                                Tile(view, viewTitle(view), count, Modifier.weight(1f)) {
                                    when (view) {
                                        "inbox" -> nav.goTop("inbox")
                                        "today" -> nav.goTop("today")
                                        "labels" -> nav.navigate(Routes.LABELS)
                                        "habits" -> nav.goTop("habits")
                                        else -> nav.navigate(Routes.view(view))
                                    }
                                }
                            }
                            if (row.size == 1) Spacer(Modifier.weight(1f))
                        }
                    }
                }
            }
            stats?.let { s ->
                item { ProductivityCard(s) { nav.navigate(Routes.STATS) } }
            }
            item {
                Row(
                    Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 20.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("On This Device", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                    IconButton(onClick = { newProject = true }) { Icon(Icons.Filled.Add, "New project") }
                }
                HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = colors.borderVariant)
            }
            // A tree: top-level projects (favourites first), each followed by its sub-projects.
            val all = shell.projects.filter { !it.isInbox }
            val ids = all.map { it.id }.toSet()
            fun subtree(p: uniffi.metis_ffi.ProjectRecord, depth: Int): List<Pair<uniffi.metis_ffi.ProjectRecord, Int>> =
                listOf(p to depth) + all.filter { it.parentId == p.id }.flatMap { subtree(it, depth + 1) }
            val projects = all.filter { it.parentId == null || it.parentId !in ids }
                .sortedByDescending { it.isFavorite }
                .flatMap { subtree(it, 0) }
            if (projects.isEmpty()) {
                item {
                    Text(
                        "No projects yet. Tap + to make one.",
                        color = colors.textMuted,
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            }
            items(projects, key = { it.first.id }) { (p, depth) ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable { nav.navigate(Routes.project(p.id)) }
                        .padding(start = 16.dp + 20.dp * depth, end = 16.dp, top = 12.dp, bottom = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (p.emoji.isNotEmpty()) {
                        Text(p.emoji, Modifier.width(22.dp))
                    } else {
                        Box(Modifier.width(22.dp)) { ColorDot(p.color) }
                    }
                    Spacer(Modifier.width(10.dp))
                    Text(p.name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (p.isFavorite) {
                        Icon(Icons.Filled.Star, "Favourite", Modifier.size(14.dp), tint = colors.textMuted)
                        Spacer(Modifier.width(8.dp))
                    }
                    if (p.openCount > 0) Text("${p.openCount}", color = colors.textMuted, style = MaterialTheme.typography.labelLarge)
                }
            }
            if (archivedCount > 0) {
                item {
                    Row(
                        Modifier.fillMaxWidth().clickable { nav.navigate(Routes.ARCHIVED) }.padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        MetisIcon("history", null, size = 20.dp, tint = colors.textMuted)
                        Spacer(Modifier.width(12.dp))
                        Text("Archived projects", style = MaterialTheme.typography.bodyLarge, color = colors.textMuted, modifier = Modifier.weight(1f))
                        Text("$archivedCount", color = colors.textMuted, style = MaterialTheme.typography.labelLarge)
                    }
                }
            }
            if (more.isNotEmpty()) item {
                Text(
                    "More views",
                    style = MaterialTheme.typography.titleMedium,
                    modifier = Modifier.padding(start = 16.dp, top = 24.dp, bottom = 6.dp),
                )
                HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = colors.borderVariant)
            }
            items(more, key = { it }) { view ->
                val title = viewTitle(view)
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable {
                            when (view) {
                                "inbox", "today", "habits" -> nav.goTop(view)
                                "labels" -> nav.navigate(Routes.LABELS)
                                else -> nav.navigate(Routes.view(view))
                            }
                        }
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    MetisIcon(viewIcon(view), null, size = 20.dp, tint = colors.filter(view))
                    Spacer(Modifier.width(12.dp))
                    Text(title, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                    val n = shell.counts[view]?.count ?: 0
                    if (n > 0) Text("$n", color = colors.textMuted, style = MaterialTheme.typography.labelLarge)
                }
            }
            item {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable { nav.navigate(Routes.verify(null)) }
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    MetisIcon("shield-check", null, size = 20.dp, tint = colors.notarized)
                    Spacer(Modifier.width(12.dp))
                    Text("Verify a proof", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                }
            }
        }
    }

    if (newProject) {
        ProjectDialog(vm, null, onDismiss = { newProject = false }, onCreated = { id -> if (id > 0) nav.navigate(Routes.project(id)) })
    }
}

@Composable
private fun Tile(view: String, title: String, count: Int, modifier: Modifier, onClick: () -> Unit) {
    val colors = Metis.colors
    Column(
        modifier
            .clip(RoundedCornerShape(14.dp))
            .background(colors.tile)
            .clickable(onClick = onClick)
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            MetisIcon(viewIcon(view), null, size = 24.dp, tint = colors.filter(view))
            Spacer(Modifier.weight(1f))
            if (count > 0) Text("$count", style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Normal), color = colors.textMuted)
        }
        Spacer(Modifier.height(12.dp))
        Text(title, style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Medium))
    }
}

@Composable
private fun ProductivityCard(s: StatsRecord, onClick: () -> Unit) {
    val colors = Metis.colors
    Column(
        Modifier
            .padding(start = 16.dp, end = 16.dp, top = 14.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.panel)
            .clickable(onClick = onClick)
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            MetisIcon("chart-column", null, size = 20.dp)
            Spacer(Modifier.width(10.dp))
            Text("Today ${s.completedToday}/${s.dailyGoal}", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
            if (s.streak > 0) {
                MetisIcon("flame", null, size = 16.dp, tint = colors.textMuted)
                Spacer(Modifier.width(4.dp))
                Text("${s.streak} day${if (s.streak == 1) "" else "s"}", style = MaterialTheme.typography.labelLarge, color = colors.textMuted)
            }
        }
        Spacer(Modifier.height(10.dp))
        LinearProgressIndicator(
            progress = { (s.completedToday.toFloat() / s.dailyGoal.coerceAtLeast(1)).coerceIn(0f, 1f) },
            modifier = Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp)),
            color = colors.accent,
            trackColor = colors.border,
            drawStopIndicator = {},
        )
    }
}
