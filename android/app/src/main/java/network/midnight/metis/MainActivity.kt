package network.midnight.metis

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import network.midnight.metis.ui.MetisRoot
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Appearance
import network.midnight.metis.ui.theme.MetisTheme
import network.midnight.metis.ui.theme.StyleSet

/** What an incoming intent asks for. */
sealed interface Launch {
    data class QuickAdd(val text: String) : Launch
    data class OpenTask(val id: Long) : Launch
    data class VerifyProof(val uri: Uri) : Launch
    data class ImportBackup(val uri: Uri) : Launch
    data class Invite(val json: String) : Launch
}

/** A team invite (JSON with the team, its secret and the carrier). */
fun looksLikeInvite(text: String): Boolean {
    val t = text.trim()
    return t.startsWith("{") && "\"secret\"" in t && "\"team\"" in t && "\"carrier\"" in t
}

class MainActivity : ComponentActivity() {
    private val vm: MetisViewModel by viewModels()
    private val launch = mutableStateOf<Launch?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) launch.value = parse(intent)
        setContent {
            val settings by vm.settings.collectAsStateWithLifecycle()
            val s = settings
            MetisTheme(
                styleSet = StyleSet.of(s?.styleSet ?: "Mono"),
                appearance = Appearance.of(s?.appearance ?: "Dark"),
                followSystem = s?.systemAppearance ?: true,
                accent = s?.accent ?: "Blue",
            ) {
                // Status and navigation bar icons follow the app's theme, not the
                // system's: Midnight Electric is dark even on a light phone.
                val dark = network.midnight.metis.ui.theme.Metis.colors.isDark
                androidx.compose.runtime.LaunchedEffect(dark) {
                    val transparent = android.graphics.Color.TRANSPARENT
                    val style = if (dark) SystemBarStyle.dark(transparent) else SystemBarStyle.light(transparent, transparent)
                    enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
                }
                MetisRoot(vm, launch.value, onLaunchHandled = { launch.value = null })
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        parse(intent)?.let { launch.value = it }
    }

    override fun onResume() {
        super.onResume()
        // Dates roll over and reminders fire while the app is in the background.
        vm.refresh()
    }

    private fun parse(intent: Intent?): Launch? {
        intent ?: return null
        return when (intent.action) {
            Intent.ACTION_SEND -> {
                val text = listOfNotNull(
                    intent.getStringExtra(Intent.EXTRA_SUBJECT),
                    intent.getStringExtra(Intent.EXTRA_TEXT),
                ).joinToString(" ").trim()
                when {
                    text.isEmpty() -> null
                    looksLikeInvite(intent.getStringExtra(Intent.EXTRA_TEXT).orEmpty()) -> Launch.Invite(intent.getStringExtra(Intent.EXTRA_TEXT)!!)
                    else -> Launch.QuickAdd(text)
                }
            }
            ACTION_NEW_TASK -> Launch.QuickAdd("")
            ACTION_OPEN_TASK -> intent.getLongExtra(EXTRA_TASK_ID, -1).takeIf { it >= 0 }?.let { Launch.OpenTask(it) }
            Intent.ACTION_VIEW -> intent.data?.let { uri ->
                // A small JSON file: an invite, a proof, or a backup.
                val head = runCatching {
                    contentResolver.openInputStream(uri)?.use { readUpTo(it, 256 * 1024).decodeToString() }
                }.getOrNull().orEmpty()
                when {
                    looksLikeInvite(head) -> Launch.Invite(head)
                    "\"commitment\"" in head || uri.lastPathSegment.orEmpty().contains("proof") -> Launch.VerifyProof(uri)
                    else -> Launch.ImportBackup(uri)
                }
            }
            else -> null
        }
    }

    private fun readUpTo(stream: java.io.InputStream, maxBytes: Int): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        val buf = ByteArray(8192)
        var remaining = maxBytes
        while (remaining > 0) {
            val n = stream.read(buf, 0, minOf(buf.size, remaining))
            if (n <= 0) break
            out.write(buf, 0, n)
            remaining -= n
        }
        return out.toByteArray()
    }

    companion object {
        const val ACTION_NEW_TASK = "network.midnight.metis.NEW_TASK"
        const val ACTION_OPEN_TASK = "network.midnight.metis.OPEN_TASK"
        const val EXTRA_TASK_ID = "task_id"
    }
}
