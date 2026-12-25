// Ported from echo-muse (MIT, Copyright (c) 2026 Atsushi Nakamura), whose
// protocol layer is derived from Meta's muse-gadget-sdk (Apache-2.0).
// See NOTICE-muse-gadget.md in the repository root for attribution and the
// list of modifications (package rename, API 25 compatibility, altvOS identity).
package com.altvos.muse

// Only controls call timeouts. Never discard quiet PCM based on this estimate.
class SpeechActivity(private val frameMs: Long) {
    private var durationMs = 0L

    fun update(rms: Int): Boolean {
        // Reference device: idle RMS around 20–60, quiet speech around 150–250.
        durationMs = if (rms >= 120) durationMs + frameMs else 0L
        return durationMs >= 80
    }

    fun reset() {
        durationMs = 0
    }
}
