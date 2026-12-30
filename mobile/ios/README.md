# VersyxDesk for iOS

Native SwiftUI, Metal, VideoToolbox, and AVAudioEngine client for **VersyxDesk** targeting iOS 17.0+ (iPhone & iPad), powered by `crates/versyxdesk-mobile-core` (UniFFI).

## Fast Pure-Swift Unit Tests (macOS, No Simulator Required)

```bash
swift test --package-path mobile/ios
```

`Package.swift` builds and tests `VersyxAtomics` + `VersyxDeskLogic` (models, Mission Control, Vault coordinator, pairing parser, trackpad/direct-touch engines, sticky modifiers, IME commit parser, lock-free SPSC audio ring buffer, and viewport reducer) with zero `UIKit` or `XCFramework` dependencies.

## Full iOS App Build & Simulator Tests (macOS + Xcode 15.4+ + XcodeGen)

1. Generate UniFFI Swift bindings (`versyxdesk_mobile_core.swift`, `versyxdesk_mobile_coreFFI.h`, and `versyxdesk_mobile_coreFFI.modulemap`) into `mobile/ios/Generated/`:
   ```bash
   ./scripts/generate-mobile-bindings.sh
   ```
2. Build a **static-library-only** `mobile/ios/Frameworks/VersyxDeskMobileCore.xcframework` for `aarch64-apple-ios` and `aarch64-apple-ios-sim` (without duplicating `module.modulemap` inside the XCFramework slices, because `project.yml` binds the canonical modulemap via `-Xcc -fmodule-map-file=$(SRCROOT)/Generated/versyxdesk_mobile_coreFFI.modulemap`):
   ```bash
   xcodebuild -create-xcframework \
     -library target/aarch64-apple-ios/release/libversyxdesk_mobile_core.a \
     -library target/aarch64-apple-ios-sim/release/libversyxdesk_mobile_core.a \
     -output mobile/ios/Frameworks/VersyxDeskMobileCore.xcframework
   ```
3. Generate `VersyxDesk.xcodeproj` and test on Simulator:
   ```bash
   cd mobile/ios
   xcodegen generate
   xcodebuild test \
     -project VersyxDesk.xcodeproj \
     -scheme VersyxDesk \
     -destination 'platform=iOS Simulator,name=iPhone 15'
   ```

## Fonts & Licensing

Bundled `Geist` and `Geist Mono` fonts under `App/Resources/Fonts/` are licensed under the SIL Open Font License 1.1 (`OFL.txt`).
