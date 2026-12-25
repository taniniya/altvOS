// Orchestration adapted from echo-muse EchoMuseService.kt (MIT, Copyright
// (c) 2026 Atsushi Nakamura): minimal subset only — BLE pairing window,
// control link loop with token rotation and VM wake, and one realtime
// voice call at a time. See NOTICE-muse-gadget.md in the repository root.
package com.altvos.muse

import android.content.Context
import android.media.AudioRecord
import android.os.SystemClock
import android.util.Log
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

/** Callbacks into the Java facade. All may arrive on background threads. */
interface MuseGadgetCallbacks {
    /** state: unpaired / pairing / paired / connecting / ready / in-call */
    fun onLinkState(state: String, status: String)
    fun onPairingStatus(message: String)
    fun onPaired(username: String)
    fun onPairingClosed(reason: String)
    /** Accumulated assistant transcript for the current call. */
    fun onTranscript(text: String, done: Boolean)
    /** phase: connecting / listening / thinking / speaking */
    fun onCallPhase(phase: String)
    fun onCallEnded(reason: String)
}

class MuseGadgetCore(context: Context, private val callbacks: MuseGadgetCallbacks) {
    private val appContext: Context = context.applicationContext
    // Private app storage only; SDK token and pairing never leave filesDir.
    private val store = GadgetStateStore(File(appContext.filesDir, "musegadget"))
    private val scope = CoroutineScope(
        SupervisorJob() + Dispatchers.IO +
            CoroutineExceptionHandler { _, e -> Log.w(TAG, "background error: ${e.message}") }
    )

    @Volatile private var pairingOpen = false
    @Volatile private var linkConnected = false
    @Volatile private var museName = "Muse"
    @Volatile private var statusText = ""
    private var bleServer: AndroidBlePairingServer? = null
    private var linkJob: Job? = null
    private var linkStop: CompletableDeferred<Unit>? = null
    private var rotateJob: Job? = null
    private val wakeGate = WakeGate(SystemClock::elapsedRealtime)
    private val rotationGate = RotationGate(SystemClock::elapsedRealtime)

    private val callActive = AtomicBoolean(false)
    @Volatile private var currentCall: RealtimeVoiceCall? = null
    @Volatile private var callMic: AudioRecord? = null
    @Volatile private var hangupRequested = false

    fun isPaired(): Boolean = store.loadPairing() != null
    fun hasSdkToken(): Boolean = !store.loadSdkToken().isNullOrBlank()
    fun pairedUsername(): String = store.loadPairing()?.username ?: ""
    fun bleName(): String = store.loadOrCreateIdentity().bleName
    fun isPairing(): Boolean = pairingOpen
    fun isInCall(): Boolean = callActive.get()
    fun isLinkConnected(): Boolean = linkConnected

    fun state(): String = when {
        callActive.get() -> "in-call"
        pairingOpen -> "pairing"
        !isPaired() -> "unpaired"
        linkConnected -> "ready"
        linkJob?.isActive == true -> "connecting"
        else -> "paired"
    }

    private fun emit(status: String = statusText) {
        statusText = status
        callbacks.onLinkState(state(), status)
    }

    /** Load any saved pairing and start the control link if paired. */
    fun start() {
        if (isPaired()) {
            emit("ペアリング済み")
            ensureLinkLoop()
            ensureRotationLoop()
        } else {
            emit("未ペアリング")
        }
    }

    fun saveSdkToken(token: String) {
        GadgetStateStore.validateSdkToken(token)
        store.saveSdkToken(token.trim())
    }

    fun clearSdkToken() = store.clearSdkToken()

    fun unpair() {
        hangupCall("unpaired")
        stopPairing()
        linkStop?.complete(Unit)
        store.unpair()
        linkConnected = false
        emit("未ペアリング")
    }

    // ---- BLE pairing -------------------------------------------------------

    /** Starts BLE advertising; returns the advertised name. Throws on failure. */
    fun startPairing(timeoutSeconds: Int = 600): String {
        stopPairing()
        val server = AndroidBlePairingServer(
            context = appContext,
            store = store,
            onStatusUpdate = { message ->
                callbacks.onPairingStatus(message)
                if (pairingOpen) emit(message)
            },
            onProvisionCommitted = {
                // Pairing record is saved; drop any old-owner link session.
                linkStop?.complete(Unit)
                linkConnected = false
            },
            onPairedSuccess = { saved ->
                pairingOpen = false
                bleServer = null
                emit("ペアリング済み")
                callbacks.onPaired(saved.username)
                ensureLinkLoop()
                ensureRotationLoop()
            },
            onClosed = { reason ->
                val wasOpen = pairingOpen
                pairingOpen = false
                bleServer = null
                if (wasOpen) {
                    emit(if (isPaired()) "ペアリング済み" else "未ペアリング")
                    callbacks.onPairingClosed(reason)
                }
            },
        )
        val identity = server.start(timeoutSeconds)
        bleServer = server
        pairingOpen = true
        emit("BLEペアリング待機中")
        return identity.bleName
    }

    fun stopPairing() {
        val server = bleServer
        bleServer = null
        pairingOpen = false
        server?.stop()
    }

    // ---- Control link ------------------------------------------------------

    private fun deviceDescription(nodeId: String): DeviceDescription {
        val healthCmd = JSONObject()
            .put("description", "Report link state and uptime of the altvOS Muse gadget.")
            .put("required", JSONObject())
            .put("optional", JSONObject())
        return DeviceDescription(
            nodeId = nodeId,
            displayName = "altvOS",
            version = MuseApi.APP_VERSION,
            modelId = "altvos-tank",
            modelName = "altvOS",
            guide = DEVICE_GUIDE_MD,
            commands = mapOf("device.health" to healthCmd),
        )
    }

    private fun ensureLinkLoop() {
        if (linkJob?.isActive == true) return
        linkJob = scope.launch {
            var backoffMs = 2_000L
            val authGate = AuthRejectionGate()
            while (isActive) {
                val pairing = store.loadPairing()
                if (pairing == null) {
                    linkConnected = false
                    if (!pairingOpen && !callActive.get()) emit("未ペアリング")
                    delay(3_000L)
                    continue
                }
                val ownerKey = pairing.ownerKey()
                val apiRoot = ServerHosts.apiRoot(pairing.apiUrlV2)
                val (vms, status) = MuseApi.fetchVmsWithStatus(pairing.accessToken, apiRoot)
                if (!isActive || !store.pairingMatchesOwner(ownerKey)) continue
                if (authGate.onFetchStatus(ownerKey, status)) {
                    val rotated = rotateDeviceToken(pairing)
                    val waitMs = authGate.delayAfterRefreshMs(ownerKey, rotated.first, rotated.second)
                    if (isActive && waitMs > 0L && store.pairingMatchesOwner(ownerKey)) {
                        linkConnected = false
                        emit("認証更新待機中")
                        delay(waitMs)
                    }
                    continue
                }
                val chosen = MuseApi.selectVm(vms, pairing.preferredVmId)
                val vmId = chosen?.let { MuseApi.vmSessionId(it) } ?: ""
                if (chosen == null || vmId.isEmpty()) {
                    if (store.pairingMatchesOwner(ownerKey)) {
                        linkConnected = false
                        emit("Muse VM取得待機中")
                    }
                    delay(backoffMs)
                    backoffMs = (backoffMs * 2).coerceAtMost(60_000L)
                    continue
                }

                val stopDef = CompletableDeferred<Unit>()
                linkStop = stopDef
                val startedMs = SystemClock.elapsedRealtime()
                if (!callActive.get()) emit("Museに接続中…")
                val session = LinkSession(
                    noiseHost = ServerHosts.noiseHost(pairing.noiseHost),
                    vmId = vmId,
                    vmAuthToken = chosen.vmAuthToken,
                    device = deviceDescription(pairing.nodeId),
                    registerDevice = true,
                    ownerGuard = { store.pairingMatchesOwner(ownerKey) },
                    onRegistered = { resolvedName ->
                        if (!resolvedName.isNullOrBlank()) museName = resolvedName
                        linkConnected = true
                        if (!callActive.get()) emit("$museName 接続済み")
                    },
                    onCommand = { name, _ ->
                        if (!store.pairingMatchesOwner(ownerKey)) {
                            JSONObject().put("ok", false).put("error", "unpaired")
                        } else when (name) {
                            "device.health" -> JSONObject()
                                .put("ok", true)
                                .put("model", "altvos-tank")
                                .put("version", MuseApi.APP_VERSION)
                                .put("uptime_ms", SystemClock.elapsedRealtime())
                                .put("in_call", callActive.get())
                            else -> JSONObject().put("ok", false).put("error", "unsupported command")
                        }
                    },
                )
                val outcome = try {
                    session.run(stopDef)
                } catch (_: Exception) {
                    LinkOutcome.CLOSED
                }
                linkConnected = false
                if (!isActive) break
                if (!store.pairingMatchesOwner(ownerKey)) continue
                when (outcome) {
                    LinkOutcome.UNPAIRED -> {
                        if (store.unpairIfOwner(ownerKey)) {
                            emit("Muse側からペアリングが解除されました")
                            callbacks.onPairingClosed("Muse側からペアリングが解除されました")
                        }
                    }
                    LinkOutcome.UNREACHABLE -> {
                        if (!callActive.get()) emit("Muse VMを起こしています…")
                        wakeGate.request(ownerKey, vmId) {
                            val current = store.loadPairing()
                                ?.takeIf { it.ownerKey() == ownerKey } ?: return@request null
                            MuseApi.wakeVm(
                                current.accessToken, vmId,
                                ServerHosts.apiRoot(current.apiUrlV2),
                            )
                        }
                        delay(5_000L)
                    }
                    LinkOutcome.STOPPED -> delay(500L)
                    else -> {
                        val livedMs = SystemClock.elapsedRealtime() - startedMs
                        backoffMs = if (livedMs >= 30_000L) 1_500L
                            else (backoffMs * 2).coerceAtMost(60_000L)
                        if (!callActive.get()) emit("$museName 再接続中…")
                        delay(backoffMs)
                    }
                }
            }
        }
    }

    private fun ensureRotationLoop() {
        if (rotateJob?.isActive == true) return
        rotateJob = scope.launch {
            while (isActive) {
                delay(60_000L)
                val pairing = store.loadPairing() ?: continue
                val ageSec = System.currentTimeMillis() / 1000L - pairing.accessTokenSavedAt
                if (ageSec >= 3 * 3600L) rotateDeviceToken(pairing)
            }
        }
    }

    private suspend fun rotateDeviceToken(pairing: SavedPairing): Pair<Boolean, Int?> =
        rotationGate.run(pairing.refreshToken) {
            val result = store.rotate(pairing) {
                MuseApi.refreshDeviceToken(
                    refreshToken = pairing.refreshToken,
                    deviceId = pairing.nodeId,
                    apiRoot = ServerHosts.apiRoot(pairing.apiUrlV2),
                    sdkToken = try { store.loadSdkToken() } catch (_: Exception) { null },
                )
            }
            if (result.second == 401 && store.loadPairing() == null) {
                linkConnected = false
                emit("デバイストークンが拒否されました。再ペアリングしてください。")
                callbacks.onPairingClosed("デバイストークンが拒否されました。再ペアリングしてください。")
            }
            result
        }

    // ---- Realtime voice call ----------------------------------------------

    /** Starts a voice call if paired and not already in one. Mic permission
     *  must already be granted by the caller. Returns false if not started. */
    fun startVoiceCall(): Boolean {
        val pairing = store.loadPairing() ?: return false
        if (!callActive.compareAndSet(false, true)) return false
        hangupRequested = false
        emit("Museに接続中…")
        callbacks.onCallPhase("connecting")
        scope.launch {
            var track: AndroidPcm24kTrack? = null
            var voiceLinkStop: CompletableDeferred<Unit>? = null
            var endReason = "closed"
            try {
                val session = openVoiceSession(pairing)
                if (session == null) {
                    endReason = "connect_failed"
                    callbacks.onTranscript("Museに接続できませんでした。通信状態を確認して、もう一度どうぞ。", true)
                    return@launch
                }
                voiceLinkStop = session.second
                val createdTrack = AndroidPcm24kTrack()
                track = createdTrack
                val record = AndroidMic24kCapture().openRecord()
                callMic = record
                record.startRecording()
                val source = object : VoicePcmSource {
                    private val shorts = ShortArray(RealtimeVoiceCall.FRAME_SAMPLES)
                    override suspend fun nextFrame(): ByteArray? {
                        var filled = 0
                        while (filled < shorts.size) {
                            if (!callActive.get() || hangupRequested) return null
                            val read = try {
                                record.read(shorts, filled, shorts.size - filled)
                            } catch (_: Exception) {
                                return null
                            }
                            if (read <= 0) return null
                            filled += read
                        }
                        return AndroidMic24kCapture.shortsToLittleEndianBytes(shorts, filled)
                    }
                }
                val silenceTimer = CallSilenceTimer { seconds ->
                    if (seconds > 0) emit("あと${seconds}秒で通話を終了します")
                }
                val transcript = StringBuilder()
                var activeResponseId: String? = null
                val call = RealtimeVoiceCall(
                    session = session.first,
                    deviceId = pairing.nodeId,
                    threadId = null,
                    screen = true,
                    halfDuplex = true,
                    silenceTimer = silenceTimer,
                    overallTimeoutSec = 300.0,
                    onRemoteCleanupFailed = { _, _ ->
                        // Phase 1: no persistent end-call retry queue.
                        Log.w(TAG, "remote end-call cleanup was not acknowledged")
                    },
                    onEvent = { event ->
                        when (event) {
                            is VoiceCallEvent.Ready -> {
                                emit("聞いています…")
                                callbacks.onCallPhase("listening")
                            }
                            is VoiceCallEvent.WorkingChanged ->
                                callbacks.onCallPhase(if (event.working) "thinking" else "listening")
                            is VoiceCallEvent.TranscriptDelta -> {
                                if (event.responseId != activeResponseId) {
                                    activeResponseId = event.responseId
                                    if (transcript.isNotEmpty()) transcript.append("\n\n")
                                }
                                transcript.append(event.text)
                                silenceTimer.reply(transcript.takeLast(32).toString())
                                callbacks.onCallPhase("speaking")
                                callbacks.onTranscript(transcript.toString().takeLast(2400), false)
                            }
                            is VoiceCallEvent.TranscriptDone -> {
                                if (event.text.isNotEmpty()) {
                                    silenceTimer.reply(event.text)
                                    if (transcript.isEmpty()) transcript.append(event.text)
                                    callbacks.onTranscript(
                                        transcript.toString().takeLast(2400), true)
                                }
                            }
                            is VoiceCallEvent.AudioLevel ->
                                callbacks.onCallPhase(if (event.speaking) "speaking" else "listening")
                            is VoiceCallEvent.PlaybackFlushed ->
                                callbacks.onCallPhase("listening")
                            is VoiceCallEvent.InputSuppressed -> Unit
                        }
                    },
                )
                currentCall = call
                endReason = call.run(source, createdTrack)
            } catch (_: CancellationException) {
                endReason = "cancelled"
            } catch (e: Exception) {
                endReason = "error"
                Log.w(TAG, "voice call failed: ${e.message}")
                callbacks.onTranscript("通話エラー: ${e.message ?: "切断されました"}", true)
            } finally {
                currentCall = null
                voiceLinkStop?.complete(Unit)
                try { callMic?.stop() } catch (_: Exception) { }
                try { callMic?.release() } catch (_: Exception) { }
                callMic = null
                try { track?.release() } catch (_: Exception) { }
                callActive.set(false)
                emit(if (linkConnected) "$museName 接続済み"
                    else if (isPaired()) "ペアリング済み" else "未ペアリング")
                callbacks.onCallEnded(endReason)
            }
        }
        return true
    }

    fun hangupCall(reason: String = "user_hangup") {
        hangupRequested = true
        currentCall?.requestHangup(reason)
    }

    /** Fresh Noise session for one call, with one wake-and-retry attempt. */
    private suspend fun openVoiceSession(
        pairing: SavedPairing,
    ): Pair<LinkSession, CompletableDeferred<Unit>>? {
        val ownerKey = pairing.ownerKey()
        val apiRoot = ServerHosts.apiRoot(pairing.apiUrlV2)
        var (vms, status) = MuseApi.fetchVmsWithStatus(pairing.accessToken, apiRoot)
        if (status == 401) {
            val (updated, _) = rotateDeviceToken(pairing)
            if (!updated || !store.pairingMatchesOwner(ownerKey)) return null
            val refreshed = store.loadPairing()?.takeIf { it.ownerKey() == ownerKey }
                ?: return null
            val retry = MuseApi.fetchVmsWithStatus(refreshed.accessToken, apiRoot)
            vms = retry.first
            status = retry.second
        }
        if (vms.isEmpty()) {
            Log.w(TAG, "fetch_vms empty (HTTP ${status ?: "no answer"})")
            return null
        }
        val targetVm = MuseApi.selectVm(vms, pairing.preferredVmId) ?: vms.first()
        var vmId = MuseApi.vmSessionId(targetVm)
        var vmToken = targetVm.vmAuthToken
        if (vmId.isEmpty()) return null
        val noiseHost = ServerHosts.noiseHost(pairing.noiseHost)

        for (attempt in 1..2) {
            if (!callActive.get() || hangupRequested) return null
            val stopDef = CompletableDeferred<Unit>()
            val candidate = LinkSession(
                noiseHost = noiseHost,
                vmId = vmId,
                vmAuthToken = vmToken,
                device = deviceDescription(pairing.nodeId),
                registerDevice = false,
                appId = "hatch-web",
                ownerGuard = { store.pairingMatchesOwner(ownerKey) },
            )
            val sessionJob = scope.launch {
                val outcome = try {
                    candidate.run(stopDef)
                } catch (_: Exception) {
                    LinkOutcome.CLOSED
                }
                if (outcome == LinkOutcome.UNREACHABLE && attempt == 1 && callActive.get()) {
                    emit("Muse VMを起こしています…")
                    wakeGate.request(ownerKey, vmId) {
                        val current = store.loadPairing()
                            ?.takeIf { it.ownerKey() == ownerKey } ?: return@request null
                        MuseApi.wakeVm(
                            current.accessToken, vmId,
                            ServerHosts.apiRoot(current.apiUrlV2),
                        )
                    }
                }
            }
            try {
                candidate.waitTransportReady(20_000L)
                if (!callActive.get() || hangupRequested) {
                    stopDef.complete(Unit)
                    sessionJob.cancel()
                    return null
                }
                return candidate to stopDef
            } catch (e: CancellationException) {
                stopDef.complete(Unit)
                sessionJob.cancel()
                throw e
            } catch (_: Exception) {
                stopDef.complete(Unit)
                sessionJob.join()
                if (!callActive.get() || hangupRequested || attempt == 2) return null
                emit("Muse VMを起こしています…")
                delay(4_000L)
                val latestAccess = store.loadPairing()
                    ?.takeIf { it.ownerKey() == ownerKey }?.accessToken ?: return null
                val refreshedVms = MuseApi.fetchVmsWithStatus(latestAccess, apiRoot).first
                val updated = MuseApi.selectVm(refreshedVms, vmId)
                if (updated != null) {
                    vmId = MuseApi.vmSessionId(updated).ifEmpty { vmId }
                    vmToken = updated.vmAuthToken
                }
            }
        }
        return null
    }

    companion object {
        private const val TAG = "AltvMuseGadget"
        private const val DEVICE_GUIDE_MD = """# altvOS Muse gadget

altvOS is a tvOS-style launcher running on a Fire TV Stick (tank) or similar
Android TV device. This gadget connects the launcher to Muse:

- Realtime voice conversation from the assistant overlay (microphone button
  or voice-assist key), with the assistant transcript shown as subtitles.
- `device.health` reports link state, version, and uptime.

There is no camera and no text-chat endpoint; local launcher commands
(app launch, volume, media keys) are handled on-device by altvOS itself.
"""
    }
}
