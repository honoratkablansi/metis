package network.midnight.metis.ui.screens

import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.MidnightProgress
import uniffi.metis_ffi.StakeRecord

private val quiet = object : MidnightProgress {
    override fun onStep(label: String) {}
}

/** Stake tNIGHT on a habit (test networks): a referee settles each week. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun StakeDialog(vm: MetisViewModel, habitId: Long, habitName: String, weekStart: String, onDismiss: () -> Unit) {
    var amount by remember { mutableStateOf("5") }
    var weeks by remember { mutableIntStateOf(4) }
    var referee by remember { mutableStateOf("") }
    var forfeit by remember { mutableStateOf("") }
    val slider = remember { SliderState(4f, 50, 1f..52f) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Stake on “$habitName”") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Test networks only. The tNIGHT is locked in the stake contract; each week a referee marks it met (it comes back) or missed.", color = Metis.colors.textMuted)
                OutlinedTextField(amount, { amount = it }, label = { Text("tNIGHT per week") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal))
                Text("$weeks week${if (weeks == 1) "" else "s"}")
                Slider(slider, onValueChange = { v -> slider.value = v; weeks = Math.round(v).coerceIn(1, 52) })
                OutlinedTextField(referee, { referee = it }, label = { Text("Referee's id") }, singleLine = true)
                OutlinedTextField(forfeit, { forfeit = it }, label = { Text("Missed weeks go to (empty: stay locked)") }, singleLine = true)
            }
        },
        confirmButton = {
            TextButton(enabled = amount.isNotBlank() && referee.isNotBlank(), onClick = {
                onDismiss()
                vm.say("Staking… proving takes about a minute")
                // Stake weeks start with this habit week, so they match the habit's weeks.
                vm.mutate(success = "Staked on “$habitName”") { it.stakeOnHabit(habitId, amount, weeks, referee, forfeit, weekStart, quiet) }
            }) { Text("Stake") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Your stakes and the ones you referee, week by week. */
@Composable
fun StakesScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val context = LocalContext.current
    var stakes by remember { mutableStateOf<List<StakeRecord>?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var me by remember { mutableStateOf("") }
    var reload by remember { mutableIntStateOf(0) }
    LaunchedEffect(reload) {
        me = runCatching { vm.core { it.myRefereeId() } }.getOrDefault("")
        runCatching { vm.core { it.stakes() } }.onSuccess { stakes = it; error = null }.onFailure { error = it.message }
    }
    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Stakes", nav) }) { padding ->
        LazyColumn(Modifier.padding(padding).fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item {
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(colors.panel).padding(12.dp)) {
                    Text("Your referee id", style = MaterialTheme.typography.titleSmall)
                    Text(me.ifEmpty { "…" }, style = MaterialTheme.typography.bodySmall)
                    TextButton(onClick = {
                        context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Metis referee id", me))
                        vm.say("Copied")
                    }) { Text("Copy") }
                }
            }
            error?.let { item { Text(it, color = colors.danger) } }
            val list = stakes
            if (list != null && list.isEmpty()) item { EmptyState("target", "No stakes", "Stake on a habit from its ⋮ menu.") }
            items(list.orEmpty(), key = { it.id }) { s ->
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(colors.elevated).padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text((s.habitName ?: "Someone's habit") + " · ${s.perWeek} tNIGHT a week", style = MaterialTheme.typography.titleSmall)
                    Text(if (s.mine) "Your stake" else "You referee it", color = colors.textMuted, style = MaterialTheme.typography.labelMedium)
                    s.weeks.forEach { w ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Week ${w.week + 1} · ${w.starts}", modifier = Modifier.weight(1f))
                            when {
                                w.outcome.isNotEmpty() -> Text(w.outcome.replaceFirstChar { it.uppercase() }, color = colors.textMuted)
                                s.iReferee -> {
                                    TextButton(onClick = { vm.mutate(success = "Settled", then = { reload++ }) { it.settleStakeWeek(s.id, w.week, true) } }) { Text("Met") }
                                    TextButton(onClick = { vm.mutate(success = "Settled", then = { reload++ }) { it.settleStakeWeek(s.id, w.week, false) } }) { Text("Missed") }
                                }
                                else -> TextButton(onClick = { vm.mutate(success = "Claimed", then = { reload++ }) { it.expireStakeWeek(s.id, w.week) } }) { Text("Claim") }
                            }
                        }
                    }
                }
            }
        }
    }
}
