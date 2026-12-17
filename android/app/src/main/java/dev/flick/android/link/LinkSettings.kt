package dev.flick.android.link

import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.flick.android.FlickPalette
import dev.flick.android.Hairline
import dev.flick.android.ModeRow
import dev.flick.android.SectionLabel
import dev.flick.android.SettingsTextField
import dev.flick.android.SetupCard
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** A flick://link/pair link opened from a desktop's QR code, waiting for Settings to show it. */
object LinkIntents {
    private val mutablePending = MutableStateFlow<LinkCodes.PairLink?>(null)
    val pending: StateFlow<LinkCodes.PairLink?> = mutablePending.asStateFlow()

    /** True when [intent] was a pairing link (kept for Settings, never paired without the user). */
    fun take(intent: Intent?): Boolean {
        val data = intent?.dataString ?: return false
        if (intent.action != Intent.ACTION_VIEW) return false
        val link = LinkCodes.parsePairLink(data) ?: return false
        mutablePending.value = link
        return true
    }

    fun clear() {
        mutablePending.value = null
    }
}

/** The name of the default device, for the chip on the home screen; null when it is this phone. */
fun linkTargetName(store: LinkStore): String? =
    store.defaultTarget?.let { id -> store.desktops().firstOrNull { it.id == id }?.name }

private const val DEFAULT_PORT = 8767

/** Settings → Link: paired computers, pairing, and the default device. */
@Composable
internal fun LinkSection() {
    val context = LocalContext.current
    val store = remember { LinkStore(context) }
    val discovery = remember { LinkDiscovery(context) }
    val scope = rememberCoroutineScope()
    val found by discovery.found.collectAsState()
    val pendingLink by LinkIntents.pending.collectAsState()
    var desktops by remember { mutableStateOf(store.desktops()) }
    var defaultTarget by remember { mutableStateOf(store.defaultTarget) }
    var isPairing by remember { mutableStateOf(false) }
    var isBusy by remember { mutableStateOf(false) }
    var note by remember { mutableStateOf("") }
    var qrPin by remember { mutableStateOf<String?>(null) }
    val addressField = rememberTextFieldState()
    val codeField = rememberTextFieldState()

    DisposableEffect(isPairing) {
        if (isPairing) discovery.start()
        onDispose { discovery.stop() }
    }
    LaunchedEffect(pendingLink) {
        val link = pendingLink ?: return@LaunchedEffect
        isPairing = true
        addressField.setTextAndPlaceCursorAtEnd(if (link.port == DEFAULT_PORT) link.host else "${link.host}:${link.port}")
        codeField.setTextAndPlaceCursorAtEnd(link.code)
        qrPin = link.pin
        note = "Pair with ${link.name.ifEmpty { "this computer" }}? Check the code matches the one on its screen."
        LinkIntents.clear()
    }

    fun refresh() {
        desktops = store.desktops()
        defaultTarget = store.defaultTarget
    }

    SectionLabel("Link")
    SetupCard {
        Text(
            "Speak here and have it done on your Mac or PC, or the other way round. " +
                "Pair with Flick on a computer on the same Wi-Fi.",
            fontSize = 13.sp,
            lineHeight = 18.sp,
            color = FlickPalette.secondaryText,
        )
        desktops.forEach { desktop ->
            Hairline()
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(desktop.name, fontSize = 16.sp, fontWeight = FontWeight.Medium, color = FlickPalette.primaryText)
                    Text(
                        LinkRoute.kindName(desktop.kind) + " · " + desktop.hosts.firstOrNull().orEmpty(),
                        fontSize = 13.sp,
                        color = FlickPalette.secondaryText,
                    )
                }
                Pill("Remove", filled = false) {
                    scope.launch {
                        LinkPairing.remove(store, desktop)
                        refresh()
                    }
                }
            }
        }
        Hairline()
        if (!isPairing) {
            Pill("Pair with a computer", filled = true) {
                isPairing = true
                note = ""
            }
        } else {
            Text(
                "On the computer: Settings → Link → Pair new device. Pick it below or type its address, then the code it shows.",
                fontSize = 13.sp,
                lineHeight = 18.sp,
                color = FlickPalette.secondaryText,
            )
            val nearby = found.values.filter { node -> desktops.none { it.id == node.id } }
            nearby.forEach { node ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clickable {
                            addressField.setTextAndPlaceCursorAtEnd(
                                if (node.port == DEFAULT_PORT) node.host else "${node.host}:${node.port}",
                            )
                        }
                        .padding(vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Nearby: ", fontSize = 14.sp, color = FlickPalette.tertiaryText)
                    Text(node.name, fontSize = 15.sp, fontWeight = FontWeight.Medium, color = FlickPalette.primaryText)
                    Text("  ${node.host}", fontSize = 13.sp, color = FlickPalette.secondaryText)
                }
            }
            if (nearby.isEmpty()) {
                Text("Looking for computers on this Wi-Fi…", fontSize = 13.sp, color = FlickPalette.tertiaryText)
            }
            SettingsTextField(
                label = "Address",
                textFieldState = addressField,
                placeholder = "192.168.1.20",
                keyboardType = KeyboardType.Uri,
            )
            SettingsTextField(label = "Pairing code", textFieldState = codeField, placeholder = "ABCD-EFGH-JKMN-PQRS")
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Pill(if (isBusy) "Pairing…" else "Pair", filled = true) {
                    if (isBusy) return@Pill
                    val typed = addressField.text.toString().trim()
                    val host = typed.substringBeforeLast(':').takeIf { typed.count { it == ':' } == 1 } ?: typed
                    val port = typed.substringAfterLast(':', "").toIntOrNull()
                        ?.takeIf { typed.count { it == ':' } == 1 } ?: DEFAULT_PORT
                    isBusy = true
                    note = ""
                    scope.launch {
                        note = try {
                            val desktop = LinkPairing.join(store, host, port, codeField.text.toString(), qrPin)
                            isPairing = false
                            qrPin = null
                            codeField.setTextAndPlaceCursorAtEnd("")
                            refresh()
                            "Paired with ${desktop.name}."
                        } catch (refused: LinkException) {
                            refused.message ?: "Pairing failed."
                        } catch (_: Exception) {
                            "Couldn't reach that computer. Check the address and that Link is on there."
                        }
                        isBusy = false
                    }
                }
                Pill("Cancel", filled = false) {
                    isPairing = false
                    qrPin = null
                    note = ""
                }
            }
        }
        if (note.isNotEmpty()) Text(note, fontSize = 13.sp, lineHeight = 18.sp, color = FlickPalette.secondaryText)
    }

    if (desktops.isNotEmpty()) {
        SectionLabel("Default device")
        SetupCard {
            ModeRow(
                title = "This phone",
                explanation = "Requests run here unless you name a device: “on my Mac, …”.",
                isSelected = defaultTarget == null,
                onSelect = { store.defaultTarget = null; refresh() },
            )
            desktops.forEach { desktop ->
                Hairline()
                ModeRow(
                    title = desktop.name,
                    explanation = "Everything you say runs there unless you name another device.",
                    isSelected = defaultTarget == desktop.id,
                    onSelect = { store.defaultTarget = desktop.id; refresh() },
                )
            }
        }
    }
}

@Composable
private fun Pill(label: String, filled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .clip(CircleShape)
            .background(if (filled) FlickPalette.solid else FlickPalette.fieldBackground)
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Text(
            label,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
            color = if (filled) FlickPalette.ink else FlickPalette.primaryText,
        )
    }
}

/** The small "→ Mac" chip on the home screen. */
@Composable
internal fun LinkTargetChip(name: String) {
    Row(
        Modifier
            .clip(CircleShape)
            .background(FlickPalette.fieldBackground)
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("→", fontSize = 13.sp, color = FlickPalette.tertiaryText)
        Spacer(Modifier.width(6.dp))
        Text(name, fontSize = 13.sp, fontWeight = FontWeight.Medium, color = FlickPalette.primaryText, maxLines = 1)
    }
}
