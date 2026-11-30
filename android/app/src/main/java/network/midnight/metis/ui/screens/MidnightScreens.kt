package network.midnight.metis.ui.screens

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import network.midnight.metis.midnight.MidnightJob
import network.midnight.metis.midnight.NotarizeService
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.MidnightProgress
import uniffi.metis_ffi.MidnightSettingsRecord
import uniffi.metis_ffi.NotarizationRecord
import uniffi.metis_ffi.WalletRecord
import uniffi.metis_ffi.midnightAvailable

private val NETWORKS = listOf("preview" to "Preview (test network)", "preprod" to "Preprod (test network)", "undeployed" to "Local devnet")

/** Settings → Midnight: Notarize on/off, network, the wallet. */
@Composable
fun MidnightScreen(vm: MetisViewModel, nav: NavHostController) {
    val colors = Metis.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var s by remember { mutableStateOf<MidnightSettingsRecord?>(null) }
    var wallet by remember { mutableStateOf<WalletRecord?>(null) }
    var walletStep by remember { mutableStateOf<String?>(null) }
    var walletError by remember { mutableStateOf<String?>(null) }
    var pickNetwork by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { s = vm.core { it.midnightSettings() } }

    fun save(next: MidnightSettingsRecord) {
        s = next
        wallet = null
        vm.mutate { it.updateMidnightSettings(next) }
    }

    fun refreshWallet() {
        walletError = null
        walletStep = "Syncing the wallet…"
        scope.launch {
            val r = runCatching {
                vm.core { c ->
                    c.walletStatus(object : MidnightProgress {
                        override fun onStep(label: String) { walletStep = label }
                    })
                }
            }
            walletStep = null
            r.onSuccess { wallet = it }.onFailure { walletError = it.message }
        }
    }

    Scaffold(containerColor = colors.background, topBar = { SimpleTopBar("Midnight", nav) }) { padding ->
        val st = s ?: return@Scaffold
        Column(Modifier.padding(padding).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                "Notarize proves that a task existed in a given form by a given time, on the Midnight blockchain, " +
                    "without publishing it: only a commitment goes on-chain. While it's off, Metis makes no network calls for it.",
                color = colors.textMuted,
                style = MaterialTheme.typography.bodyMedium,
            )
            if (!midnightAvailable()) {
                Text("This build has no Midnight support.", color = colors.danger)
                return@Column
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Notarize", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                Switch(st.enabled, { save(st.copy(enabled = it)) }, modifier = Modifier.testTag("notarizeSwitch"))
            }
            if (!st.enabled) return@Column
            Row(Modifier.fillMaxWidth().clickable { pickNetwork = true }.padding(vertical = 8.dp)) {
                Column(Modifier.weight(1f)) {
                    Text("Network")
                    Text(NETWORKS.firstOrNull { it.first == st.network }?.second ?: st.network, color = colors.textMuted)
                }
            }
            var node by remember(st.network) { mutableStateOf(st.nodeUrl.orEmpty()) }
            var indexer by remember(st.network) { mutableStateOf(st.indexerUrl.orEmpty()) }
            var contract by remember(st.network) { mutableStateOf(st.contractAddress.orEmpty()) }
            OutlinedTextField(node, { node = it }, label = { Text("Node (empty: the network's default)") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri), modifier = Modifier.fillMaxWidth())
            OutlinedTextField(indexer, { indexer = it }, label = { Text("Indexer (empty: the network's default)") }, singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri), modifier = Modifier.fillMaxWidth())
            OutlinedTextField(contract, { contract = it }, label = { Text("Notary contract") }, singleLine = true, modifier = Modifier.fillMaxWidth())
            TextButton(onClick = { save(st.copy(nodeUrl = node, indexerUrl = indexer, contractAddress = contract)) }) { Text("Save") }

            Text("Wallet", style = MaterialTheme.typography.titleMedium)
            val w = wallet
            when {
                walletStep != null -> Text(walletStep!!, color = colors.textMuted)
                w != null -> Column(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(colors.panel).padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(w.address, style = MaterialTheme.typography.bodySmall, modifier = Modifier.testTag("walletAddress"))
                    Text("${w.night} tNIGHT · ${w.dust} DUST" + if (w.synced) "" else " (still syncing)")
                    if (w.unregisteredNightUtxos > 0) Text("${w.unregisteredNightUtxos} NIGHT output(s) not generating DUST yet", color = colors.textMuted)
                    w.notReady?.let { Text("Not ready: $it", color = colors.danger) }
                }
                else -> Text("Not checked yet.", color = colors.textMuted)
            }
            walletError?.let { Text(it, color = colors.danger) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { refreshWallet() }, enabled = walletStep == null, colors = ButtonDefaults.buttonColors(containerColor = colors.accent, contentColor = colors.onAccent)) { Text("Check wallet") }
                w?.faucetUrl?.let { url -> OutlinedButton(onClick = { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }) { Text("Faucet") } }
            }
            if (w != null && w.unregisteredNightUtxos > 0) {
                OutlinedButton(onClick = {
                    walletStep = "Registering for DUST…"
                    scope.launch {
                        val r = runCatching { vm.core { it.registerDust() } }
                        walletStep = null
                        vm.say(r.fold({ "Registered $it output(s); DUST builds up over the next minutes" }, { it.message ?: "Failed" }))
                    }
                }) { Text("Register for DUST") }
            }
            TextButton(onClick = { nav.navigate(network.midnight.metis.ui.Routes.STAKES) }) { Text("Stakes…") }
            if (st.network == "undeployed" && w != null) {
                OutlinedButton(onClick = {
                    walletStep = "Deploying a stake contract…"
                    scope.launch {
                        val r = runCatching { vm.core { it.deployStakeContract() } }
                        walletStep = null
                        vm.say(r.fold({ "Stake contract $it" }, { it.message ?: "Deploy failed" }))
                    }
                }) { Text("Deploy a stake contract (devnet)") }
            }
            if (st.network == "undeployed" && w != null) {
                OutlinedButton(onClick = {
                    walletStep = "Deploying a notary contract…"
                    scope.launch {
                        val r = runCatching { vm.core { it.deployNotaryContract() } }
                        walletStep = null
                        r.onSuccess { addr -> s = vm.core { it.midnightSettings() }; vm.say("Deployed $addr") }
                            .onFailure { vm.say(it.message ?: "Deploy failed") }
                    }
                }) { Text("Deploy a notary contract (devnet)") }
            }
        }
    }
    if (pickNetwork) {
        ChoiceDialog("Network", NETWORKS.map { it.first }, { id -> NETWORKS.first { it.first == id }.second }, s?.network, { pickNetwork = false }) { id ->
            pickNetwork = false
            s?.let { save(it.copy(network = id, nodeUrl = null, indexerUrl = null, proofServerUrl = null, contractAddress = null, stakeContract = null)) }
            vm.viewModelScopeLaunch { s = vm.core { it.midnightSettings() } }
        }
    }
}

/** Task Details' Notarize tile and the task's notarizations with their proofs. */
@Composable
fun NotarizeSection(vm: MetisViewModel, itemId: Long, title: String) {
    val colors = Metis.colors
    val context = LocalContext.current
    val rev by vm.revision.collectAsState()
    val job by NotarizeService.job.collectAsState()
    var list by remember { mutableStateOf<List<NotarizationRecord>>(emptyList()) }
    var enabled by remember { mutableStateOf(false) }
    var exporting by remember { mutableStateOf<Long?>(null) }
    LaunchedEffect(itemId, rev, job) {
        val (l, e) = vm.core { c -> c.notarizations(itemId) to c.midnightSettings().enabled }
        list = l
        enabled = e
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val id = exporting ?: return@rememberLauncherForActivityResult
        exporting = null
        uri ?: return@rememberLauncherForActivityResult
        vm.viewModelScopeLaunch {
            runCatching {
                val json = vm.core { it.proofJson(id) }
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri, "wt")!!.use { it.write(json.toByteArray()) } }
            }.onSuccess { vm.say("Proof saved") }.onFailure { vm.say(it.message ?: "Couldn't save the proof") }
        }
    }
    if (!midnightAvailable() || (!enabled && list.isEmpty())) return
    val confirmed = list.firstOrNull { it.status == "confirmed" }
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp))
            .background(if (confirmed != null) colors.notarized.copy(alpha = 0.12f) else colors.panel)
            .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            MetisIcon("shield-check", null, tint = colors.notarized)
            Spacer(Modifier.width(8.dp))
            Text(
                when {
                    confirmed != null -> "Notarized · block ${confirmed.blockHeight}"
                    list.any { it.status == "submitted" } -> "Sent, waiting for a block"
                    else -> "Notarize"
                },
                style = MaterialTheme.typography.titleSmall,
                modifier = Modifier.weight(1f),
            )
            if (enabled) {
                TextButton(enabled = job !is MidnightJob.Running, onClick = { NotarizeService.notarizeTask(context, itemId, title) }) {
                    Text(if (confirmed != null) "Again" else "Notarize")
                }
            }
        }
        (job as? MidnightJob.Running)?.let { Text(it.step, color = colors.textMuted, style = MaterialTheme.typography.bodySmall) }
        (job as? MidnightJob.Failed)?.let { Text(it.message, color = colors.danger, style = MaterialTheme.typography.bodySmall) }
        if (confirmed?.changedSince == true) Text("The task changed since; the proof shows the earlier version.", color = colors.textMuted, style = MaterialTheme.typography.bodySmall)
        list.filter { it.status == "confirmed" }.forEach { n ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("${n.network} · block ${n.blockHeight}", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                TextButton(onClick = { exporting = n.id; save.launch(safeName(title) + ".metis-proof.json") }) { Text("Export proof") }
            }
        }
    }
}

fun safeName(s: String): String = s.map { if (it.isLetterOrDigit()) it else '-' }.joinToString("").trim('-').take(60).ifEmpty { "proof" }

fun openUrl(context: Context, url: String) = context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
