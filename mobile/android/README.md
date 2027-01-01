# VersyxDesk Android Client

Native Android 8.0+ (`minSdk = 26`, `targetSdk = 35`, `compileSdk = 35`) remote desktop and AI Co-Pilot Companion client for **VersyxDesk**, built with Kotlin, Jetpack Compose, `MediaCodec` zero-copy `SurfaceView` video decoding, native **Oboe** low-latency audio (`app/src/main/cpp/`), hardware-backed `AndroidKeyStore` + `BiometricPrompt`, and the shared Rust `versyxdesk-mobile-core` UniFFI SDK.

---

## Prerequisites

- **JDK 17** (Temurin 17 recommended)
- **Android SDK** (`platforms;android-35`, `build-tools;35.0.0`, `platform-tools`)
- **Android NDK `27.2.12479018`** (`ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"`)
- **CMake `3.22.1`** (installed via Android SDK Manager)
- **Gradle `8.11.1`** (note: `gradle/wrapper/gradle-wrapper.jar` is intentionally omitted from Git for binary hygiene; run `gradle -p mobile/android ...`, use `gradle/actions/setup-gradle@v4` in CI, or open `mobile/android/` directly in Android Studio)
- **Rust stable** with Android targets and `cargo-ndk`:
  ```bash
  rustup target add aarch64-linux-android x86_64-linux-android
  cargo install cargo-ndk --locked
  ```

---

## Local Build & Test

Run all commands from the repository root.

### 1. Generate Kotlin UniFFI Bindings

```bash
bash scripts/generate-mobile-bindings.sh --profile debug --kotlin-only
```

Generated bindings are written to `mobile/android/app/src/main/java/uniffi/versyxdesk_mobile_core/` (gitignored).

### 2. Cross-Compile Rust `libversyxdesk_mobile_core.so` (16 KB ELF Page Alignment)

Android 15+ (`targetSdk = 35`) requires 16 KB `PT_LOAD` alignment on all native libraries (`arm64-v8a` and `x86_64`). CMake already passes `-DANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES=ON` for `libversyx_oboe.so`; Rust `lld` requires explicit linker flags:

```bash
export ANDROID_NDK_HOME="${ANDROID_HOME}/ndk/27.2.12479018"
CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
cargo ndk --platform 26 -t arm64-v8a -t x86_64 \
  -o mobile/android/app/src/main/jniLibs \
  build --locked -p versyxdesk-mobile-core
```

For release builds, pass `--release` to both `generate-mobile-bindings.sh` (`--profile release --kotlin-only`) and `cargo ndk ... build --locked --release`.

### 3. Run Unit, Compose & Instrumented Tests

```bash
# All 18 JVM + Robolectric Jetpack Compose test suites
gradle -p mobile/android :app:testDebugUnitTest --stacktrace

# Build Debug APKs (universal + arm64-v8a + x86_64) + Instrumented Test APK
gradle -p mobile/android :app:assembleDebug :app:assembleDebugAndroidTest --stacktrace

# Run real-device / API 34+ Emulator instrumented tests (loads real Rust + Oboe .so)
gradle -p mobile/android :app:connectedDebugAndroidTest --stacktrace
```

### 4. Build Release APKs (GitHub Releases) or Play Store App Bundle (`.aab`)

```bash
# Signed GitHub Releases APKs (universal + arm64-v8a + x86_64)
VERSYX_KEYSTORE_PATH=/path/to/versyx-release.jks \
VERSYX_KEYSTORE_PASSWORD=... \
VERSYX_KEY_ALIAS=... \
VERSYX_KEY_PASSWORD=... \
gradle -p mobile/android :app:assembleRelease \
  -PversyxVersionName=0.3.0 -PversyxVersionCode=300000 --stacktrace

# Google Play Store App Bundle (.aab with R8 minification & resource shrinking)
gradle -p mobile/android :app:bundleRelease -PversyxBundle=true \
  -PversyxVersionName=0.3.0 -PversyxVersionCode=300000 --stacktrace
```

### 5. Verify Signatures & 16 KB ELF Page Alignment

```bash
# Verify 16 KB PT_LOAD alignment on every .so and uncompressed 16 KB ZIP alignment in APKs
bash scripts/verify-android-16kb-alignment.sh \
  mobile/android/app/build/outputs/apk/release/*.apk \
  mobile/android/app/build/outputs/bundle/release/app-release.aab

# Verify APK v2/v3 signing blocks
"$ANDROID_HOME/build-tools/35.0.0/apksigner" verify --verbose --print-certs \
  mobile/android/app/build/outputs/apk/release/app-universal-release.apk
```

---

## Distribution & Signing Notes

- **Direct GitHub Releases APKs (`.github/workflows/release.yml`):**
  - Published alongside Windows executables as `VersyxDesk-Android-universal.apk`, `VersyxDesk-Android-arm64-v8a.apk`, and `VersyxDesk-Android-x86_64.apk`, hashed in `SHA256SUMS.txt` alongside `THIRD_PARTY_LICENSES_MOBILE.txt`.
  - Requires repository secrets `VERSYX_ANDROID_KEYSTORE_BASE64`, `VERSYX_ANDROID_KEYSTORE_PASSWORD`, `VERSYX_ANDROID_KEY_ALIAS`, and `VERSYX_ANDROID_KEY_PASSWORD`. When unset (e.g., forks), Android APK publishing is gracefully skipped without interrupting Windows releases.
- **Google Play Store `.aab` (`.github/workflows/mobile-release.yml`):**
  - Builds `-PversyxBundle=true` (switching from `splits.abi` to `ndk.abiFilters`), uploads the signed `.aab` and R8 `mapping.txt` to Google Play (`internal` / `alpha` / `beta` track) when `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` is configured.
  - **Play App Signing vs Direct APK:** Google Play re-signs `.aab` uploads with your Play App Signing key, so Play Store installs and direct GitHub APK installs have distinct signing certificates and cannot upgrade in-place across channels.
  - **Data Safety:** Import `mobile/android/store/play-data-safety.csv` in Play Console (**App content -> Data safety -> Import from CSV**). VersyxDesk collects and shares zero user data (`PSL_DATA_COLLECTION_COLLECTS_PERSONAL_DATA = FALSE`), uses zero analytics/ad SDKs, encrypts all remote traffic in transit via TLS 1.3 / SSH-2, and hardware-seals local secrets via `AndroidKeyStore`. Because Google Play periodically adds new CSV schema rows, diff against a fresh Play Console CSV export before submitting major updates.

---

## Dependency & License Policy

VersyxDesk Android uses strictly **Apache-2.0 / MIT / BSD** runtime dependencies (AndroidX, Jetpack Compose, CameraX, ZXing `core`, Oboe, JNA under Apache-2.0, Kotlin Coroutines & Serialization, bundled Geist OFL-1.1 fonts). **Zero** Google Play Services, ML Kit, Firebase, or Huawei HMS dependencies are allowed.

Compliance is enforced in CI via:

```powershell
pwsh -File scripts/audit-licenses.ps1 -Check
```
