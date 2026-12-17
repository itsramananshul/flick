package dev.flick.android.link

import java.io.IOException
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/**
 * Flick Link while Flick is on (docs/link.md). This phone:
 * - keeps a long poll open to each paired desktop's inbox and runs the tasks,
 *   stops and confirmation answers it gets, reporting progress back;
 * - sends "on my Mac, ..." (or everything, with a default target) to the
 *   right node and mirrors its progress, questions and result here;
 * - passes "stop" on to every paired desktop.
 * Every [Host] call happens on [scope]'s (main) thread.
 */
class LinkNode(
    private val store: LinkStore,
    private val discovery: LinkDiscovery,
    private val scope: CoroutineScope,
    private val host: Host,
) {
    interface Host {
        fun caption(text: String)
        fun speak(text: String)
        suspend fun confirm(summary: String): Boolean
        /** Runs [text] on this phone without routing it again. False when busy. */
        fun runHere(text: String): Boolean
        fun stopHere()
    }

    private data class Inbound(val desktopId: String, val id: String)

    private var polls: List<Job> = emptyList()
    private var rosterJob: Job? = null
    private var relay: Job? = null
    private var inbound: Inbound? = null
    private val notes = ArrayDeque<String>()
    private var lastCaption = ""
    private var pendingConfirm: JSONObject? = null
    private val remoteAnswers = ConcurrentHashMap<String, CompletableDeferred<Boolean>>()
    private val rosters = ConcurrentHashMap<String, LinkRoute.Node>()
    private val seen = ConcurrentHashMap<String, Long>()

    val isRelaying: Boolean get() = relay?.isActive == true
    val hasDesktops: Boolean get() = store.desktops().isNotEmpty()

    private var watch: Job? = null

    /** Starts, and restarts whenever pairing changes in Settings. */
    fun start() {
        if (watch != null) return
        watch = scope.launch {
            var lastDesktops: List<LinkStore.Desktop>? = null
            LinkStore.version.collect {
                val now = store.desktops()
                if (now != lastDesktops) {
                    lastDesktops = now
                    restart()
                }
            }
        }
    }

    private fun restart() {
        stopPolling()
        if (!hasDesktops) return
        discovery.start()
        polls = store.desktops().map { desktop -> scope.launch { pollInbox(desktop.id) } }
        rosterJob = scope.launch {
            while (isActive) {
                refreshRosters()
                delay(ROSTER_MILLIS)
            }
        }
    }

    fun stop() {
        watch?.cancel()
        watch = null
        relay?.cancel()
        stopPolling()
    }

    private fun stopPolling() {
        polls.forEach { it.cancel() }
        polls = emptyList()
        rosterJob?.cancel()
        discovery.stop()
    }

    // region Calls

    private suspend fun call(desktop: LinkStore.Desktop, op: String, body: JSONObject, timeoutMillis: Int = 8_000): JSONObject =
        withContext(Dispatchers.IO) {
            val token = store.token(desktop.id) ?: throw LinkException(401, "${desktop.name} is not paired with this phone.")
            val found = discovery.found.value[desktop.id]?.host
            val hosts = (desktop.hosts + listOfNotNull(found)).distinct()
            var failure: Exception? = null
            for (host in hosts) {
                try {
                    val answer = LinkWire.post(host, desktop.port, op, body, desktop.pin, token, store.nodeId, timeoutMillis)
                    if (host == found) store.addHost(desktop.id, host)
                    seen[desktop.id] = System.currentTimeMillis()
                    return@withContext answer
                } catch (unreachable: IOException) {
                    failure = unreachable
                } catch (refused: LinkException) {
                    if (refused.status != 495) throw refused
                    failure = refused
                }
            }
            throw (failure as? LinkException) ?: LinkException(503, "${desktop.name} is not reachable.")
        }

    private fun desktop(id: String?): LinkStore.Desktop? = store.desktops().firstOrNull { it.id == id }

    // endregion

    // region A desktop asks this phone

    private suspend fun pollInbox(desktopId: String) {
        while (scope.isActive) {
            val desktop = desktop(desktopId) ?: return
            try {
                val batch = call(desktop, "inbox", JSONObject().put("wait", INBOX_WAIT_SECONDS), (INBOX_WAIT_SECONDS + 10) * 1_000)
                handle(desktop, batch)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (refused: LinkException) {
                delay(if (refused.status == 401) 30_000 else 3_000)
            } catch (_: Exception) {
                delay(3_000)
            }
        }
    }

    private suspend fun handle(desktop: LinkStore.Desktop, batch: JSONObject) {
        val confirms = batch.optJSONArray("confirms") ?: JSONArray()
        for (i in 0 until confirms.length()) {
            val answer = confirms.optJSONObject(i) ?: continue
            remoteAnswers.remove(answer.optString("confirm_id"))?.complete(answer.optBoolean("approved", false))
        }
        val stops = batch.optJSONArray("stops") ?: JSONArray()
        for (i in 0 until stops.length()) {
            val id = stops.optString(i)
            if (id == "*") relay?.cancel()
            val running = inbound
            if (running != null && (id == "*" || id == running.id)) host.stopHere()
        }
        val tasks = batch.optJSONArray("tasks") ?: JSONArray()
        for (i in 0 until tasks.length()) {
            val task = tasks.optJSONObject(i) ?: continue
            val id = task.optString("id")
            val text = task.optString("text").take(2_000)
            if (inbound != null || text.isBlank() || isRelaying) {
                report(desktop.id, id, "failed", message = "${store.nodeName} is busy with another task.")
                continue
            }
            inbound = Inbound(desktop.id, id)
            notes.clear()
            pendingConfirm = null
            report(desktop.id, id, "active")
            val origin = task.optString("origin").take(40)
            if (origin.isNotEmpty()) host.caption("From $origin: $text")
            if (!host.runHere(text)) {
                inbound = null
                report(desktop.id, id, "failed", message = "${store.nodeName} is busy.")
            }
        }
    }

    private fun report(desktopId: String, id: String, state: String, message: String = "") {
        val desktop = desktop(desktopId) ?: return
        val body = JSONObject().put("id", id).put("state", state).put("notes", JSONArray(notes.toList()))
            .put("confirm", if (state == "active") pendingConfirm ?: JSONObject.NULL else JSONObject.NULL)
            .put("message", message.take(1_000))
        scope.launch { runCatching { call(desktop, "report", body, 6_000) } }
    }

    /** A status line of the task running here. */
    fun progress(text: String) {
        val running = inbound ?: return
        if (text.isBlank() || notes.lastOrNull() == text) return
        notes.addLast(text.take(500))
        while (notes.size > 20) notes.removeFirst()
        report(running.desktopId, running.id, "active")
    }

    fun captioned(text: String) {
        lastCaption = text
    }

    /** The task running here finished with [reply]. */
    fun finished(reply: String) {
        val running = inbound ?: return
        inbound = null
        report(running.desktopId, running.id, "done", reply)
    }

    /** The task running here ended without finishing (stopped, failed, timed out). */
    fun ended() {
        val running = inbound ?: return
        inbound = null
        // The reason is captioned just after the task ends.
        scope.launch {
            delay(400)
            report(running.desktopId, running.id, "stopped", lastCaption)
        }
    }

    /**
     * Asks on this phone and, for a task a desktop sent, on the device that
     * asked too. The first answer counts.
     */
    suspend fun confirmAlongside(summary: String, askHere: suspend () -> Boolean): Boolean {
        val running = inbound ?: return askHere()
        val id = UUID.randomUUID().toString()
        val remote = CompletableDeferred<Boolean>()
        remoteAnswers[id] = remote
        pendingConfirm = JSONObject().put("id", id).put("summary", summary.take(300))
        report(running.desktopId, running.id, "active")
        return try {
            kotlinx.coroutines.coroutineScope {
                val local = async { askHere() }
                select {
                    local.onAwait { it }
                    remote.onAwait { answer -> local.cancel(); answer }
                }
            }
        } finally {
            remoteAnswers.remove(id)
            pendingConfirm = null
            if (inbound == running) report(running.desktopId, running.id, "active")
        }
    }

    // endregion

    // region This phone asks another node

    /**
     * Where [request] runs. Returns the text to run on this phone, or null
     * when it went to another node (or was refused out loud).
     */
    fun route(request: String): String? {
        if (!hasDesktops) return request
        val me = LinkRoute.Node(store.nodeId, store.nodeName, "android", null)
        val desktops = store.desktops().map { LinkRoute.Node(it.id, it.name, it.kind, it.id) }
        return when (val decision = LinkRoute.route(request, me, desktops, rosters.values.toList(), store.defaultTarget, seen)) {
            is LinkRoute.Decision.Here -> decision.text
            is LinkRoute.Decision.Refused -> { host.speak(decision.reason); null }
            is LinkRoute.Decision.Remote -> { relayTo(decision.target, decision.text); null }
        }
    }

    private fun relayTo(target: LinkRoute.Node, text: String) {
        relay?.cancel()
        relay = scope.launch {
            val via = desktop(target.via)
            if (via == null) {
                host.speak("${target.name} is no longer paired.")
                return@launch
            }
            val taskId = UUID.randomUUID().toString()
            var started = false
            var asking: Job? = null
            var askingId: String? = null
            try {
                host.caption("On ${target.name}: $text")
                call(via, "run", JSONObject().put("id", taskId).put("text", text).put("target", target.id))
                started = true
                var shown = emptyList<String>()
                var status: JSONObject
                while (true) {
                    delay(POLL_MILLIS)
                    status = call(via, "status", JSONObject().put("id", taskId))
                    val now = status.optJSONArray("notes")?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty()
                    newNotes(shown, now).lastOrNull()?.let { host.caption("On ${target.name}: $it") }
                    shown = now
                    val confirm = status.optJSONObject("confirm")
                    val confirmId = confirm?.optString("id")
                    if (confirm != null && confirmId != askingId) {
                        askingId = confirmId
                        asking?.cancel()
                        asking = launch {
                            val approved = host.confirm("On ${target.name}: ${confirm.optString("summary")}")
                            runCatching {
                                call(via, "confirm", JSONObject().put("id", taskId).put("confirm_id", confirmId).put("approved", approved))
                            }
                        }
                    } else if (confirm == null && asking?.isActive == true) {
                        asking?.cancel() // answered on the other device
                        askingId = null
                    }
                    if (status.optString("state") != "active") break
                }
                asking?.cancel()
                val message = status.optString("message").take(1_000)
                if (status.optString("state") == "done") {
                    host.speak(message.ifBlank { "Done." })
                } else {
                    host.speak("Stopped on ${target.name}." + if (message.isNotBlank()) " $message" else "")
                }
            } catch (cancelled: CancellationException) {
                asking?.cancel()
                if (started) {
                    withContext(NonCancellable) {
                        runCatching { call(via, "stop", JSONObject().put("id", taskId), 3_000) }
                    }
                }
                throw cancelled
            } catch (refused: LinkException) {
                host.speak(refused.message ?: "${target.name} refused the task.")
            } catch (_: Exception) {
                host.speak("${target.name} is not reachable.")
            }
        }
    }

    /** "Stop" said on this phone: stops the task sent from here, and link tasks on every paired desktop. */
    fun userStopped() {
        relay?.cancel()
        for (desktop in store.desktops()) {
            scope.launch { runCatching { call(desktop, "stop", JSONObject().put("all", true), 3_000) } }
        }
    }

    private suspend fun refreshRosters() {
        val found = HashMap<String, LinkRoute.Node>()
        for (desktop in store.desktops()) {
            val hello = runCatching { call(desktop, "hello", JSONObject(), 4_000) }.getOrNull() ?: continue
            val peers = hello.optJSONArray("peers") ?: continue
            for (i in 0 until peers.length()) {
                val peer = peers.optJSONObject(i) ?: continue
                val id = peer.optString("id")
                if (id == store.nodeId || !peer.optBoolean("online") || !LinkCodes.isHex(id, 32)) continue
                found[id] = LinkRoute.Node(id, peer.optString("name").take(40), peer.optString("kind").take(10), desktop.id)
            }
        }
        rosters.clear()
        rosters.putAll(found)
    }

    // endregion

    companion object {
        private const val INBOX_WAIT_SECONDS = 25
        private const val POLL_MILLIS = 700L
        private const val ROSTER_MILLIS = 60_000L

        /** Notes in [now] not shown yet; the runner sends only its newest notes. */
        fun newNotes(before: List<String>, now: List<String>): List<String> {
            for (k in minOf(before.size, now.size) downTo 1) {
                if (before.takeLast(k) == now.take(k)) return now.drop(k)
            }
            return now
        }
    }
}
