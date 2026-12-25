# Muse gadget connection — third-party notices

The real-Muse gadget connection in `app/src/main/java/com/altvos/muse/`
(BLE pairing, Noise link session, realtime voice call) is ported from
**echo-muse**, with the protocol layer itself derived from Meta's
**muse-gadget-sdk**.

## echo-muse (MIT)

- Source: <https://github.com/nuitsjp/echo-muse> (local reference copy)
- Files ported: `protocol/BlePairing.kt`, `protocol/CallSilenceTimer.kt`,
  `protocol/GadgetStateStore.kt`, `protocol/MuseApiAndLink.kt`,
  `protocol/MuseTrustManager.kt`, `protocol/NoiseStack.kt`,
  `protocol/RealtimeVoiceCall.kt`, `protocol/RequestGates.kt`,
  `protocol/SpeechActivity.kt`, `ble/AndroidBleGattServer.kt`, and the
  `AndroidPcm24kTrack` / `AndroidMic24kCapture` classes from
  `audio/AndroidAudioEngine.kt` (as `AndroidAudioPcm.kt`).
- The link/voice orchestration in `MuseGadgetCore.kt` is adapted from
  echo-muse's `EchoMuseService.kt` (minimal subset: link loop, token
  rotation, VM wake, voice-call session setup).

```text
MIT License

Copyright (c) 2026 Atsushi Nakamura

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Meta muse-gadget-sdk (Apache-2.0)

- Source: <https://github.com/facebookincubator/muse-gadget-sdk>
- Used in: the protocol interoperability port listed above (pairing v5,
  Noise link framing, realtime voice events).

```text
Copyright (c) Meta Platforms, Inc. and affiliates.

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```

## Runtime Maven dependencies (fetched via Gradle)

- Kotlin standard library & coroutines (`org.jetbrains.kotlinx:kotlinx-coroutines-*`) — Apache License 2.0
- OkHttp (`com.squareup.okhttp3:okhttp`) — Apache License 2.0
- Bouncy Castle Provider (`org.bouncycastle:bcprov-jdk18on`) — MIT License

## Modifications made for altvOS

- Package renamed `jp.nuits.echomuse.*` → `com.altvos.muse` (flattened);
  `internal` visibility widened so the Java facade in `com.altvos` can call in.
- Android API 25 compatibility (altvOS minSdk is 25, echo-muse targets 30+):
  - `java.util.Base64` → `android.util.Base64` (URL-safe, no padding for pairing).
  - `Long.toUnsignedString` → manual unsigned conversion (`museUnsignedString`).
  - `java.time` (RFC 1123 date parsing, ISO-8601 call timestamps) →
    `SimpleDateFormat` equivalents.
- Device identity changed from Echo Show 5 to altvOS:
  `modelId` `echo-show-5-cronos` → `altvos-tank`, `modelName` → `altvOS`,
  HTTP user-agent, log tags, and `APP_VERSION` → `0.6.0`.
- Only the PCM playback/capture classes were taken from the audio engine;
  earcon synthesis and the software microphone enhancer were not ported.
- Avatar sync, RTC/video, and wake-word code were not ported.
