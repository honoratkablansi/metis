package network.midnight.metis.ui

import android.annotation.SuppressLint
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Alarm
import androidx.compose.material.icons.outlined.BarChart
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.CalendarToday
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Cloud
import androidx.compose.material.icons.outlined.DarkMode
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.automirrored.outlined.EventNote
import androidx.compose.material.icons.outlined.Flag
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.GridView
import androidx.compose.material.icons.outlined.History
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.automirrored.outlined.Label
import androidx.compose.material.icons.outlined.Lightbulb
import androidx.compose.material.icons.outlined.LocalFireDepartment
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Star
import androidx.compose.material.icons.outlined.TaskAlt
import androidx.compose.material.icons.outlined.Tag
import androidx.compose.material.icons.outlined.TrackChanges
import androidx.compose.material.icons.outlined.Upload
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material.icons.outlined.ViewKanban
import androidx.compose.material.icons.automirrored.outlined.ViewList
import androidx.compose.material.icons.outlined.WbSunny
import androidx.compose.material.icons.outlined.Checklist
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Approval
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.size
import network.midnight.metis.ui.theme.Metis

/** Material stand-ins for the desktop's Lucide icons (Classic, small glyphs). */
private val MATERIAL: Map<String, ImageVector> = mapOf(
    "alarm-clock" to Icons.Outlined.Alarm,
    "calendar" to Icons.Outlined.CalendarToday,
    "calendar-clock" to Icons.AutoMirrored.Outlined.EventNote,
    "calendar-days" to Icons.Outlined.CalendarMonth,
    "chart-column" to Icons.Outlined.BarChart,
    "circle-check" to Icons.Outlined.CheckCircle,
    "circle-check-big" to Icons.Outlined.TaskAlt,
    "clock" to Icons.Outlined.Schedule,
    "clock-fading" to Icons.Outlined.History,
    "cloud" to Icons.Outlined.Cloud,
    "download" to Icons.Outlined.Download,
    "file" to Icons.AutoMirrored.Outlined.InsertDriveFile,
    "file-text" to Icons.Outlined.Description,
    "file-up" to Icons.Outlined.Upload,
    "flag" to Icons.Outlined.Flag,
    "flame" to Icons.Outlined.LocalFireDepartment,
    "folder" to Icons.Outlined.Folder,
    "hard-drive-download" to Icons.Outlined.Download,
    "hash" to Icons.Outlined.Tag,
    "history" to Icons.Outlined.History,
    "house" to Icons.Outlined.Home,
    "inbox" to Icons.Outlined.Inbox,
    "keyboard" to Icons.Outlined.Keyboard,
    "layout-grid" to Icons.Outlined.GridView,
    "lightbulb" to Icons.Outlined.Lightbulb,
    "list-checks" to Icons.Outlined.Checklist,
    "list" to Icons.AutoMirrored.Outlined.ViewList,
    "monitor" to Icons.Outlined.Computer,
    "moon" to Icons.Outlined.DarkMode,
    "palette" to Icons.Outlined.Palette,
    "pin" to Icons.Outlined.PushPin,
    "search" to Icons.Outlined.Search,
    "settings" to Icons.Outlined.Settings,
    "shield-check" to Icons.Outlined.VerifiedUser,
    "square-kanban" to Icons.Outlined.ViewKanban,
    "stamp" to Icons.Outlined.Approval,
    "star" to Icons.Outlined.Star,
    "sun" to Icons.Outlined.WbSunny,
    "tag" to Icons.AutoMirrored.Outlined.Label,
    "target" to Icons.Outlined.TrackChanges,
    "trash-2" to Icons.Outlined.Delete,
)

fun materialIcon(name: String): ImageVector = MATERIAL[name] ?: Icons.Outlined.Inbox

/** The icon a filter view uses on the desktop (`view_icon`). */
fun viewIcon(view: String): String = when (view) {
    "inbox" -> "inbox"
    "today" -> "star"
    "scheduled" -> "calendar-days"
    "labels" -> "tag"
    "pinboard" -> "pin"
    "completed" -> "circle-check"
    "tomorrow" -> "sun"
    "anytime" -> "layout-grid"
    "unlabeled" -> "tag"
    "all-items" -> "list"
    "habits" -> "target"
    else -> "inbox"
}

/**
 * An icon in the active style set: the isometric drawing for the Midnight
 * sets (when one exists), otherwise the Material stand-in.
 */
@SuppressLint("DiscouragedApi", "LocalContextResourcesRead")
@Composable
fun MetisIcon(
    name: String,
    contentDescription: String?,
    modifier: Modifier = Modifier,
    tint: Color = Metis.colors.text,
    size: Dp = 22.dp,
) {
    val dir = Metis.colors.set.iconDir
    val context = LocalContext.current
    val res = if (dir != null) {
        context.resources.getIdentifier("iso_${dir}_${name.replace('-', '_')}", "drawable", context.packageName)
    } else {
        0
    }
    if (res != 0) {
        Icon(painterResource(res), contentDescription, modifier.size(size), tint = tint)
    } else {
        Icon(materialIcon(name), contentDescription, modifier.size(size), tint = tint)
    }
}
