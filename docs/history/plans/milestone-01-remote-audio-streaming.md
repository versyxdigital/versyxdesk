# Implementation Plan: Remote System Audio Streaming

End-to-end, low-latency system audio streaming from Windows hosts (`versyxdesk-host`) to the native desktop client (`versyxdesk-app`) over **Versyx Native v2 (TLS 1.3)**—with zero C/CMake build dependencies, zero idle CPU usage, silence suppression, live host-side permission control, and full backward compatibility with `v0.1.6` peers.

---

## Goals & Scope

### In Scope (This Release)
- **Host-side system audio capture (`versyxdesk-host`):** Windows WASAPI Loopback capture of the default render endpoint (system playback only—no microphone capture), working in both standalone user mode and `SYSTEM` service Session-1 worker mode.
- **Pure-Rust Opus codec (`versyxdesk-core`):** 48 kHz stereo, 20 ms frames (960 samples/channel), encoded/decoded purely in Rust (`rusty-opus` or `mousiki`—validated via unit benchmark/round-trip test in Phase 1) so `cargo build --locked --release --workspace` keeps zero external CMake/C toolchain dependencies.
- **Backward-compatible Native v2 protocol extension (`versyxdesk-core`):** Capability negotiation in `ClientAuthPayload` / `AuthResultPayload`, dedicated `AudioFrame` (`0x15`) and `SetAudio` (`0x27`) packets, and 3-tier outbound priority (`control > audio > video`) so video bursts never stall audio.
- **Host Card & IPC (`versyxdesk-host`):** Live `allow_audio` permission toggle on the Host Card (`System audio`), Named Pipe IPC (`PermissionKind::Audio`), and `--no-audio` CLI flag / `host.json` support.
- **Client playback & UI (`versyxdesk-app`):** Dedicated `cpal`-based playback thread with adaptive jitter buffer (~40–60 ms target), smooth underrun fade, active-session routing (background/detached sessions stay silent), topbar Mute/Volume control, and exposing the existing `enable_audio` checkbox for Versyx Native hosts in `host_modal.rs`.
- **Docs & Roadmap updates:** Update `docs/NATIVE-PROTOCOL.md`, `docs/ARCHITECTURE.md`, `README.md`, and mark the item shipped in `docs/ROADMAP.md` on release.

### Out of Scope (Follow-Up)
- Direct RDP `RDPSND` playback (tracked separately in `docs/ROADMAP.md` Track 2; can reuse the exact same client `AudioPlaybackEngine` later).
- Microphone forwarding (host-to-client render audio only; avoids unexpected mic privacy surface).
- Audio capture in the in-process Windows 11 Sandbox simulator (stays silent).

---

## User Review Required (Quick Decisions Before Coding)

> [!IMPORTANT]
> Please confirm these 3 small defaults before implementation begins (our recommended defaults are marked):
>
> 1. **Next release version bump:** `0.1.7` *(Recommended — matches the `0.1.x` minor-feature cadence)* or `0.2.0`?
> 2. **Default audio state for newly added Versyx Native hosts:** **Enabled by default (`true`)** with instant 1-click mute in the topbar *(Recommended — "just works" out of the box)*, or **Opt-in (`false`)** per host?
> 3. **Topbar control style:** **Split/popover button (`🔊` click-to-mute + chevron/right-click volume slider popover)** matching `Grid ▾` *(Recommended)*, or **Icon-only Mute toggle** in the topbar with the volume slider inside the Controls sidebar?

---

## Architecture Overview

```mermaid
flowchart LR
    subgraph Host["versyxdesk-host (Standalone or Session-1 Worker)"]
        WASAPI["WASAPI Loopback Thread<br/>(48kHz Stereo + DTX Silence Skip)"]
        OpusEnc["Pure-Rust Opus Encoder<br/>(20ms frames · ~96-128 kbps)"]
        AudioHub["Shared Audio Broadcast<br/>(Sleeps at 0% CPU when idle)"]
        Writer["3-Tier Biased TLS Writer<br/>ctrl_rx > audio_rx > frame_rx"]
        WASAPI --> OpusEnc --> AudioHub --> Writer
    end

    subgraph Core["versyxdesk-core (Zero Audio Hardware Deps)"]
        Proto["native_proto.rs<br/>0x15 AudioFrame · 0x27 SetAudio"]
        Direct["direct_native.rs<br/>Dedicated Bounded Audio Channel"]
        Session["DesktopSession<br/>Audio Subscriber + State"]
        Proto --> Direct --> Session
    end

    subgraph App["versyxdesk-app (Native GPUI)"]
        Playback["AudioPlaybackEngine (cpal)<br/>Opus Decode + Jitter Ring + Ramp"]
        Topbar["TopBar Mute / Volume Popover"]
        Session -- "mpsc::Receiver<NativeAudioFrame>" --> Playback
        Topbar -- "SetAudio / Volume / Mute" --> Playback
        Topbar -- "0x27 SetAudio(bool)" --> Session
    end

    Writer -- "TLS 1.3 :4685" --> Proto
```

---

## Proposed Changes by Crate

### 1. Workspace Dependencies (`Cargo.toml`)
- Add a pure-Rust Opus crate to `[workspace.dependencies]` (evaluate **`rusty-opus` 1.2.1** — `BSD-3-Clause`, zero deps, SIMD-accelerated — with **`mousiki` 0.2.1** as backup during Phase 1 compile/round-trip verification).
- Add **`wasapi` 0.28.0** (`MIT`, Windows-only) to `crates/versyxdesk-host/Cargo.toml` (or direct `windows::Win32::Media::Audio` features if cleaner—`wasapi` cleanly wraps `IMMDeviceEnumerator`, `IAudioClient`, `AUTOCONVERTPCM`, and loopback setup).
- Add **`cpal` 0.18.2** (`Apache-2.0`) to `crates/versyxdesk-app/Cargo.toml` for low-latency audio output (WASAPI on Windows today, CoreAudio/PipeWire ready for the cross-platform roadmap item).
- Keep `crates/versyxdesk-core/Cargo.toml` free of OS audio device dependencies so headless `versyxdesk-server.exe` stays lightweight and hardware-independent.

---

### 2. Wire Protocol & Core Engine (`crates/versyxdesk-core`)

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs)
- Keep `NATIVE_PROTOCOL_VERSION = 2` (zero breaking change with `v0.1.6` peers).
- Add capability negotiation fields with `#[serde(default)]`:
  - `ClientAuthPayload`: `pub enable_audio: bool` (client requests audio capability and initial stream state).
  - `AuthResultPayload`: `pub audio_supported: bool`, `pub audio_enabled: bool` (reflects host `allow_audio`), `pub audio_sample_rate: u32` (`48_000`), `pub audio_channels: u8` (`2`).
  - Zero pre-auth disclosure invariant preserved: `ServerHelloPayload` remains untouched.
- Add wire tags and constants:
  - `MAX_NATIVE_AUDIO_PACKET_BYTES: usize = 16 * 1024`
  - `TAG_AUDIO_FRAME: u8 = 0x15` (Host → Client): `[seq: u32 BE][timestamp_ms: u32 BE][sample_rate: u32 BE][channels: u8][codec: u8][payload...]` where `AudioCodec::Opus = 1`.
  - `TAG_AUDIO_STATUS: u8 = 0x16` (Host → Client): JSON `AudioStatusPayload { allowed: bool, active: bool, message: Option<String> }` so the client immediately knows if the host toggled `allow_audio` off or has no active audio device.
  - `TAG_SET_AUDIO: u8 = 0x27` (Client → Host): `[enabled: u8]` (`0` = stop streaming audio to this client, `1` = resume).
- Add `NativeAudioFrame` struct + encode/decode validation (reject sample rates outside `48_000`, channels outside `1..=2`, unknown codecs, or payloads > `MAX_NATIVE_AUDIO_PACKET_BYTES`).

#### [NEW] `crates/versyxdesk-core/src/desktop/audio.rs`
- Shared Opus encoder/decoder wrapper (`NativeAudioEncoder`, `NativeAudioDecoder`) for 48 kHz stereo 20 ms frames (`AUDIO_SAMPLE_RATE = 48_000`, `AUDIO_CHANNELS = 2`, `AUDIO_FRAME_SAMPLES = 960`), plus lightweight unit-tested helpers for:
  - Interleaved `f32` ↔ `i16` conversion and soft-clipping.
  - Channel downmix (mono → stereo duplication, 5.1/7.1 → stereo downmix) and fallback linear/Hermite resampling to 48 kHz if a host device rejects WASAPI `AUTOCONVERTPCM`.
  - RMS / peak silence detector for DTX silence suppression.

#### [MODIFY] [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs)
- Pass `enable_audio` in `ClientAuthPayload` based on `host.enable_audio` (and initial mute preference).
- Add a **separate bounded audio channel** (`mpsc::channel::<NativeAudioFrame>(8)` using `try_send` — dropping oldest/excess frames rather than blocking the reader loop!) so audio never competes with the 4-slot `DirectNativeEvent` channel used for video frames.
- Add `DirectNativeHandle::set_audio_enabled(&self, enabled: bool)` sending `NativeMessage::SetAudio(enabled)` (gated on negotiated `audio_supported == true` so we never send `0x27` to a `v0.1.6` host).
- Surface `audio_supported` and `audio_allowed` in `DirectNativeEvent::Ready` and `DirectNativeEvent::AudioStatus`.

#### [MODIFY] [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) & [types.rs](../../../crates/versyxdesk-core/src/types.rs)
- Extend `SessionInfo` with lightweight audio telemetry fields:
  - `audio_supported: bool`, `audio_allowed: bool`, `audio_streaming: bool` (whether this session has requested audio from the host).
- Add `DesktopSession::set_audio_streaming(&self, enabled: bool)` and `DesktopSession::take_audio_receiver(...)` / broadcast or watch-swappable audio sink attachment so `versyxdesk-app` attaches playback only to the currently active session.
- Add `UiPreferences` fields in [config.rs](../../../crates/versyxdesk-core/src/store/config.rs):
  - `audio_muted: bool` (default `false`), `audio_volume: f32` (default `1.0`, clamped `0.0..=1.0`).

---

### 3. Windows Host Audio Capture, IPC & Card UI (`crates/versyxdesk-host`)

#### [NEW] `crates/versyxdesk-host/src/audio.rs`
- Dedicated OS thread (`versyxdesk-host-audio`) initialized with COM MTA (`CoInitializeEx(COINIT_MULTITHREADED)`).
- **Zero idle overhead:** Blocks on a `Condvar`/`Notify` whenever `audio_listeners == 0 || !shared.allow_audio.load(Ordering::Relaxed)`, releasing the WASAPI `IAudioClient` handle completely when idle so the host never holds audio devices open unnecessarily.
- **WASAPI Loopback capture loop:**
  - Opens default `eRender` / `eConsole` endpoint in `AUDCLNT_SHAREMODE_SHARED` with `AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY` requesting 48 kHz 2ch `f32` (falling back to native mix format + `versyxdesk_core::desktop::audio` converter if a driver rejects `AUTOCONVERTPCM`).
  - Polls capture packets on a 10 ms cadence (avoids WASAPI loopback event-callback hang during silence).
  - **Silence suppression (DTX):** Checks `AUDCLNT_BUFFERFLAGS_SILENT` and peak energy threshold; after ~200 ms of continuous silence, pauses transmitting packets (`0 B/s` idle audio traffic) and resets encoder state cleanly when sound resumes.
  - **Device hot-swap & error recovery:** On `AUDCLNT_E_DEVICE_INVALIDATED`, `AUDCLNT_E_SERVICE_NOT_RUNNING`, or missing endpoint (e.g., headless PC or unplugged USB headset), releases handles and retries with bounded backoff (500 ms → 2 s) without impacting video/input.
  - Accumulates exact 20 ms (960-frame) stereo blocks, encodes with `NativeAudioEncoder`, and broadcasts `Arc<NativeAudioFrame>` on `shared.audio_tx`.

#### [MODIFY] [main.rs](../../../crates/versyxdesk-host/src/main.rs)
- Add `allow_audio: AtomicBool` (default `true`, optional `--no-audio` CLI flag and `#[serde(default = "default_true")] allow_audio: bool` in `HostAgentConfig`), `audio_listeners: AtomicU64`, `audio_wake: Arc<Notify>`, and `audio_tx: broadcast::Sender<Arc<NativeAudioFrame>>` to `SharedHostState`.
- Inside `handle_client`:
  - Track per-client `client_wants_audio: Arc<AtomicBool>` (initialized from `client_auth.enable_audio`, updated by `NativeMessage::SetAudio`).
  - Increment/decrement `shared.audio_listeners` cleanly via an RAII drop guard whenever `client_wants_audio` toggles or the client disconnects, notifying `audio_wake`.
  - Upgrade Task A (`writer_task`) to a 3-tier `biased; tokio::select!`:
    1. `ctrl_rx` (control packets)
    2. `audio_rx` (bounded capacity `5` ≈ 100 ms; subscriber drops oldest on lag so audio stays live)
    3. `frame_rx` (video frames)
  - Never emit `AudioFrame` or `AudioStatus` to legacy clients where `!client_auth.enable_audio` AND no `SetAudio` was received (preserves 100% `v0.1.6` client compatibility!).
  - Broadcast `NativeMessage::AudioStatus` to audio-capable clients when `allow_audio` changes on the host.

#### [MODIFY] [ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs), [ui.rs](../../../crates/versyxdesk-host/src/ui.rs) & [assets.rs](../../../crates/versyxdesk-host/src/assets.rs)
- Add `PermissionKind::Audio` and `#[serde(default = "default_true")] pub allow_audio: bool` to `HostSnapshot` (safe backward-compatible IPC deserialization).
- Bundle Lucide `volume-2.svg` (`HostIcon::Volume2`) in `versyxdesk-host/assets/icons/` and add the **System audio** row (`Allowed` / `Blocked`) to the Permissions section of the Host Card.
- Adjust Host Card window height / compact vertical spacing (`ui.rs`) so all 5 permission rows + update banner fit with zero clipping or overflow.

---

### 4. Client Audio Playback & Controls (`crates/versyxdesk-app`)

#### [NEW] `crates/versyxdesk-app/src/audio.rs`
- Dedicated `ClientAudioPlayer` running a non-blocking `cpal` output stream on the default playback device (48 kHz stereo `f32`, automatically resampling if the local Windows output device runs at 44.1 kHz / 96 kHz).
- **Lock-free / low-contention jitter ring buffer:**
  - Receives `NativeAudioFrame` on a background decode thread, decodes Opus → stereo `f32`, pushes into a bounded ring buffer (`~160 ms` max capacity).
  - Pre-buffers `~40 ms` (2 frames) on stream start/resume to absorb Wi-Fi/Tailscale jitter without audible choppiness.
  - If buffer backlog exceeds `~120 ms` (network burst), trims oldest queued samples smoothly to keep A/V latency tight.
  - On underrun (silence gap / packet delay), ramps smoothly down to `0.0` over ~3 ms instead of hard-stepping to zero (eliminates clicks/pops).
- Applies `muted: AtomicBool` and `volume_milli: AtomicU32` with per-sample smoothing (de-zippering) inside the `cpal` callback.
- Handles local output device loss/re-open cleanly when switching local headphones/speakers.

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), [host_modal.rs](../../../crates/versyxdesk-app/src/host_modal.rs), [assets.rs](../../../crates/versyxdesk-app/src/assets.rs)
- Wire `ClientAudioPlayer` into `VersyxDeskWorkbench`:
  - Attach playback automatically when attaching to a Native session with `enable_audio && !audio_muted`.
  - Immediately silence playback and send `SetAudio(false)` when detaching to Mission Control, switching to another session, or muting.
  - Persist `audio_muted` and `audio_volume` into `UiPreferences` via `CONFIG_STORE`.
- **Topbar (`topbar.rs`):**
  - Bundle Lucide `volume-2.svg` and `volume-x.svg` (`VersyxIcon::Volume2`, `VersyxIcon::VolumeX`).
  - Add a compact audio control in the right toolbar group for Native sessions:
    - Shows active speaker icon when streaming, crossed speaker when muted or blocked by host, and dimmed state with upgrade tooltip when connected to a pre-audio host (`< v0.1.7`).
    - Popover with volume slider (`0%–100%`), Mute toggle, and status line (`Streaming · 48 kHz Opus`, `Muted`, `Blocked on host`, or `Host update required`).
- **Host Modal (`host_modal.rs`):**
  - Surface the existing `enable_audio` checkbox (**Stream system audio**) for **Versyx Native** hosts (keeping RDP checkbox untouched or clearly labeled until `RDPSND` lands).

---

## Verification Plan

### Automated Tests (`cargo test --locked --workspace` & `cargo clippy --locked --workspace --all-targets -- -D warnings`)
1. **Protocol & codec unit tests (`versyxdesk-core`):**
   - `AudioFrame` (`0x15`), `AudioStatus` (`0x16`), and `SetAudio` (`0x27`) binary/JSON encode-decode round-trips.
   - Oversized audio packet (`> 16 KiB`), invalid sample rate, invalid channel count, and unknown codec rejection tests.
   - Pure-Rust Opus encode → decode round-trip verifying non-silent sine-wave reconstruction and silence-detector behavior.
   - Channel downmix (5.1 → stereo, mono → stereo) and 44.1 kHz → 48 kHz resampling tests.
2. **Compatibility & integration tests (`crates/versyxdesk-core/tests/engine_tests.rs`):**
   - Live loopback mock Native host + `connect_direct_native` testing:
     - Capability negotiation (`enable_audio` / `audio_supported`).
     - Legacy `v0.1.6` host handshake (no `audio_supported` field) succeeds without sending `SetAudio`.
     - Audio frames flow through the dedicated audio channel while video frames flow uninterrupted.
     - `SetAudio(false)` / `SetAudio(true)` round-trip toggles audio delivery cleanly.
3. **Host IPC & asset tests (`versyxdesk-host` & `versyxdesk-app`):**
   - `IpcRequest::SetPermission { kind: PermissionKind::Audio, value }` round-trip and backward-compatible `HostSnapshot` deserialization without `allow_audio`.
   - New SVG icon asset validity tests (`Volume2`, `VolumeX`).

### Manual & Live Windows Smoke Verification
1. Launch `versyxdesk-host` in isolated temp data dir on `127.0.0.1:14685` (both standalone mode and `SYSTEM` service mode).
2. Launch `versyxdesk` in isolated `VERSYXDESK_DATA_DIR` / `VERSYXDESK_PORT=4690`, connect to the loopback host, and verify:
   - Playing YouTube/system notification sounds on the host streams cleanly to the client with low latency and zero stutter during heavy window scrolling/video motion.
   - Pausing host audio drops audio network traffic to 0 packets/sec (silence suppression).
   - Toggling **Mute** in the topbar stops host audio streaming immediately and unmuting resumes cleanly without pops.
   - Toggling **System audio** off on the Host Card immediately blocks audio and updates the client status indicator without dropping the session.
   - Detaching to Mission Control or switching hosts immediately silences the background session.
   - Unplugging/switching the default Windows output device recovers cleanly without crashing host or client.
   - Visual QA on Host Card (`408px` width, with and without update banner) and client TopBar (wide & compact `<1360px` widths).
