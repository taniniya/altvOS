// Ported from echo-muse (MIT, Copyright (c) 2026 Atsushi Nakamura), whose
// protocol layer is derived from Meta's muse-gadget-sdk (Apache-2.0).
// See NOTICE-muse-gadget.md in the repository root for attribution and the
// list of modifications (package rename, API 25 compatibility, altvOS identity).
package com.altvos.muse

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicLong

// Extracted from echo-muse AndroidAudioEngine.kt: only the 24 kHz PCM
// playback track and microphone capture used by RealtimeVoiceCall.
// Earcon synthesis and the software mic enhancer are not ported.

class AndroidPcm24kTrack : VoicePcmSink {
    companion object {
        /** Muse voice volume slider factor (1.0 = default loud). */
        @Volatile var voiceGainFactor: Float = 1f
    }
    private val headLock = Any()
    private val writeLock = Any()
    private val released = java.util.concurrent.atomic.AtomicBoolean(false)
    private val flushGeneration = java.util.concurrent.atomic.AtomicInteger(0)
    private val minBuf = AudioTrack.getMinBufferSize(
        RealtimeVoiceCall.SAMPLE_RATE,
        AudioFormat.CHANNEL_OUT_MONO,
        AudioFormat.ENCODING_PCM_16BIT,
    ).coerceAtLeast(RealtimeVoiceCall.FRAME_BYTES * 8)

    override val queueCapacityBytes: Int = maxOf(minBuf * 2, RealtimeVoiceCall.SAMPLE_RATE * 2) // >= 1s buffer

    private val track: AudioTrack = AudioTrack.Builder()
        .setAudioAttributes(
            AudioAttributes.Builder()
                // USAGE_MEDIA so Muse's voice follows the same volume as
                // music (volume keys adjust STREAM_MUSIC); the assistant
                // stream stayed low and made the voice sound tiny.
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build()
        )
        .setAudioFormat(
            AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(RealtimeVoiceCall.SAMPLE_RATE)
                .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                .build()
        )
        .setBufferSizeInBytes(queueCapacityBytes)
        .setTransferMode(AudioTrack.MODE_STREAM)
        .build()
        .apply { play() }

    private val writtenSamples = AtomicLong(0L)
    private var lastHeadUnsigned = 0L
    private var headWrapOffset = 0L

    private fun playedSamplesLocked(): Long {
        if (released.get()) return writtenSamples.get()
        val raw = try {
            track.playbackHeadPosition.toLong() and 0xFFFFFFFFL
        } catch (_: Exception) {
            return writtenSamples.get()
        }
        if (raw < lastHeadUnsigned) {
            headWrapOffset += 0x100000000L
        }
        lastHeadUnsigned = raw
        return headWrapOffset + raw
    }

    /** Playback gain 0..1 (whisper mode ducks the reply to ~0.35). */
    fun setVolumeFactor(factor: Float) {
        if (released.get()) return
        runCatching { track.setVolume(factor.coerceIn(0f, 1f)) }
    }

    override val queuedBytes: Int
        get() = synchronized(headLock) {
            if (released.get()) return 0
            val pendingSamples = (writtenSamples.get() - playedSamplesLocked()).coerceAtLeast(0L)
            (pendingSamples * 2L).coerceAtMost(queueCapacityBytes.toLong()).toInt()
        }

    override fun writePcm(pcmIn: ByteArray): Int {
        if (pcmIn.isEmpty() || released.get()) return queuedBytes
        // Muse voice louder: 2.0x PCM gain with tanh soft limiting so
        // peaks compress instead of clipping harshly.
        val pcm = ByteArray(pcmIn.size)
        var i = 0
        while (i + 1 < pcmIn.size) {
            val sample = (pcmIn[i].toInt() and 0xFF) or (pcmIn[i + 1].toInt() shl 8)
            val boosted = (kotlin.math.tanh(sample / 32768.0 * 2.0 * voiceGainFactor) * 32767.0).toInt()
            pcm[i] = (boosted and 0xFF).toByte()
            pcm[i + 1] = ((boosted shr 8) and 0xFF).toByte()
            i += 2
        }
        val genAtStart = flushGeneration.get()
        synchronized(writeLock) {
            if (released.get() || flushGeneration.get() != genAtStart) return queuedBytes
            var offset = 0
            while (offset < pcm.size && !released.get() && flushGeneration.get() == genAtStart) {
                val written = try {
                    track.write(pcm, offset, pcm.size - offset, AudioTrack.WRITE_BLOCKING)
                } catch (_: Exception) {
                    break
                }
                if (written <= 0) break
                offset += written
                if (!released.get() && flushGeneration.get() == genAtStart) {
                    writtenSamples.addAndGet((written / 2).toLong())
                }
            }
            if (!released.get() && flushGeneration.get() == genAtStart) {
                try {
                    if (track.playState != AudioTrack.PLAYSTATE_PLAYING) {
                        track.play()
                    }
                } catch (_: Exception) {
                }
            }
        }
        return queuedBytes
    }

    override fun flushPcm(): Int {
        if (released.get()) return 0
        flushGeneration.incrementAndGet()
        val discarded = queuedBytes
        // Pause outside writeLock first so any in-flight WRITE_BLOCKING unblocks immediately.
        try {
            track.pause()
            track.flush()
        } catch (_: Exception) {
        }
        synchronized(writeLock) {
            if (!released.get()) {
                synchronized(headLock) {
                    try {
                        track.pause()
                        track.flush()
                        writtenSamples.set(0L)
                        lastHeadUnsigned = 0L
                        headWrapOffset = 0L
                        track.play()
                    } catch (_: Exception) {
                    }
                }
            }
        }
        return discarded
    }

    fun release() {
        if (!released.compareAndSet(false, true)) return
        flushGeneration.incrementAndGet()
        // Stop/flush outside writeLock first so any blocked writePcm returns immediately.
        try {
            track.pause()
            track.flush()
            track.stop()
        } catch (_: Exception) {
        }
        synchronized(writeLock) {
            synchronized(headLock) {
                writtenSamples.set(0L)
                lastHeadUnsigned = 0L
                headWrapOffset = 0L
            }
            try {
                track.release()
            } catch (_: Exception) {
            }
        }
    }
}

class AndroidMic24kCapture {
    private val minBuf = AudioRecord.getMinBufferSize(
        RealtimeVoiceCall.SAMPLE_RATE,
        AudioFormat.CHANNEL_IN_MONO,
        AudioFormat.ENCODING_PCM_16BIT,
    ).coerceAtLeast(RealtimeVoiceCall.FRAME_BYTES * 8)

    @SuppressLint("MissingPermission")
    fun openRecord(): AudioRecord {
        val sources = intArrayOf(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            MediaRecorder.AudioSource.MIC,
        )
        for (src in sources) {
            try {
                val rec = AudioRecord(
                    src,
                    RealtimeVoiceCall.SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    minBuf * 2,
                )
                if (rec.state == AudioRecord.STATE_INITIALIZED) {
                    attachEffects(rec)
                    return rec
                }
                rec.release()
            } catch (_: Exception) {
            }
        }
        throw IllegalStateException("マイク初期化に失敗しました（RECORD_AUDIO権限を確認してください）")
    }

    companion object {
        private var effects: List<android.media.audiofx.AudioEffect> = emptyList()

        /**
         * AEC only. Upstream attaches NO effects and sends the
         * VOICE_RECOGNITION source as-is; that source already runs the
         * vendor far-field processing (beamforming/NS/AGC) on this ROM.
         * The custom build stacked NoiseSuppressor + AEC + AGC effects
         * and a software enhancer on top, and recognition got bad even
         * in silence (「文房具」→「英文僕」: syllables eaten/mangled) —
         * a second NS stage is the prime suspect for eating consonants.
         * So: NS and HW AGC removed (no software enhancer is ported), AEC
         * kept for music/voice leak into the mic. Availability is logged
         * (AltvMuseMic) so a device test can confirm AEC is really active.
         */
        private fun attachEffects(rec: AudioRecord) {
            effects.forEach { runCatching { it.release() } }
            val list = mutableListOf<android.media.audiofx.AudioEffect>()
            val sid = rec.audioSessionId
            var aecOn = false
            if (AcousticEchoCanceler.isAvailable()) {
                runCatching {
                    AcousticEchoCanceler.create(sid)?.apply {
                        enabled = true; list.add(this); aecOn = enabled
                    }
                }
            }
            android.util.Log.i(
                "AltvMuseMic",
                "effects aecAvailable=${AcousticEchoCanceler.isAvailable()} aecOn=$aecOn " +
                    "nsAvailable=${NoiseSuppressor.isAvailable()} (NS intentionally off)",
            )
            effects = list
        }

        fun shortsToLittleEndianBytes(shorts: ShortArray, count: Int = shorts.size): ByteArray {
            val bytes = ByteArray(count * 2)
            ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).asShortBuffer().put(shorts, 0, count)
            return bytes
        }

        fun shortRms(shorts: ShortArray, count: Int): Int {
            if (count <= 0) return 0
            var sumSq = 0.0
            for (i in 0 until count) {
                val v = shorts[i].toDouble()
                sumSq += v * v
            }
            return kotlin.math.sqrt(sumSq / count).toInt()
        }

        fun isPureDigitalSilence(shorts: ShortArray, count: Int): Boolean {
            if (count <= 0) return true
            for (i in 0 until count) {
                if (shorts[i].toInt() != 0) return false
            }
            return true
        }
    }
}

