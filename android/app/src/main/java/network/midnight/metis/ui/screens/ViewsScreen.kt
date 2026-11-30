package network.midnight.metis.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Metis
import network.midnight.metis.ui.viewIcon

/** Every view that can be a Browse tile, as on the desktop sidebar. */
val ALL_VIEWS = listOf("inbox", "today", "scheduled", "labels", "pinboard", "completed", "tomorrow", "anytime", "unlabeled", "all-items", "habits")

/** Which views are Browse tiles, and in what order (`views_order_visible`). */
@Composable
fun ViewsScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val settings by vm.settings.collectAsState()
    val visible = settings?.viewsVisible.orEmpty()
    val hidden = ALL_VIEWS.filter { it !in visible }
    fun set(list: List<String>) = vm.updateSettings { it.copy(viewsVisible = list) }
    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Views on Browse", nav) }) { padding ->
        LazyColumn(Modifier.padding(padding).fillMaxSize()) {
            item {
                Text(
                    "Shown views are Browse's tiles, in this order. The others are listed under More views.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textMuted,
                    modifier = Modifier.padding(16.dp),
                )
            }
            items(visible + hidden, key = { it }) { view ->
                val shown = view in visible
                val ix = visible.indexOf(view)
                Row(
                    Modifier.fillMaxWidth().clickable { set(if (shown) visible - view else visible + view) }.padding(start = 8.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Checkbox(shown, { set(if (it) visible + view else visible - view) })
                    MetisIcon(viewIcon(view), null, size = 20.dp, tint = colors.filter(view))
                    Spacer(Modifier.width(12.dp))
                    Text(viewTitle(view), style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                    if (shown) {
                        IconButton(onClick = { set(visible.toMutableList().apply { add(ix - 1, removeAt(ix)) }) }, enabled = ix > 0) {
                            Icon(Icons.Filled.KeyboardArrowUp, "Move ${viewTitle(view)} up")
                        }
                        IconButton(onClick = { set(visible.toMutableList().apply { add(ix + 1, removeAt(ix)) }) }, enabled = ix < visible.size - 1) {
                            Icon(Icons.Filled.KeyboardArrowDown, "Move ${viewTitle(view)} down")
                        }
                    }
                }
            }
        }
    }
}
