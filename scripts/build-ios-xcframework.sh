#!/usr/bin/env bash
# Deterministically builds `mobile/ios/Frameworks/VersyxDeskMobileCore.xcframework`
# (static-library-only, no duplicated module.modulemap; project.yml binds Generated/versyxdesk_mobile_coreFFI.modulemap).
# Usage:
#   scripts/build-ios-xcframework.sh [--profile debug|release] [--device-only|--sim-only] [--include-x86-sim]

set -euo pipefail

PROFILE="release"
DEVICE_ONLY=0
SIM_ONLY=0
INCLUDE_X86_SIM=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --profile)
      PROFILE="${2:?--profile requires a value (debug|release)}"
      shift 2
      ;;
    --device-only)
      DEVICE_ONLY=1
      shift
      ;;
    --sim-only)
      SIM_ONLY=1
      shift
      ;;
    --include-x86-sim)
      INCLUDE_X86_SIM=1
      shift
      ;;
    -h|--help)
      sed -n '2,5p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

if [[ "$PROFILE" != "debug" && "$PROFILE" != "release" ]]; then
  echo "Invalid --profile '$PROFILE' (expected 'debug' or 'release')." >&2
  exit 2
fi

if [[ "$DEVICE_ONLY" -eq 1 && "$SIM_ONLY" -eq 1 ]]; then
  echo "--device-only and --sim-only are mutually exclusive." >&2
  exit 2
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "scripts/build-ios-xcframework.sh must run on macOS (Xcode required)." >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
OUTPUT_XCFRAMEWORK="$REPO_ROOT/mobile/ios/Frameworks/VersyxDeskMobileCore.xcframework"

CARGO_PROFILE_ARGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_PROFILE_ARGS=(--release)
fi

export CARGO_INCREMENTAL=0
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"

cd "$REPO_ROOT"

XCFRAMEWORK_ARGS=()
if [[ "$SIM_ONLY" -eq 0 ]]; then
  echo "[xcframework] Building versyxdesk-mobile-core ($PROFILE) for aarch64-apple-ios..."
  cargo build --locked -p versyxdesk-mobile-core --target aarch64-apple-ios ${CARGO_PROFILE_ARGS[@]+"${CARGO_PROFILE_ARGS[@]}"}
  IOS_DEVICE_LIB="$REPO_ROOT/target/aarch64-apple-ios/$PROFILE/libversyxdesk_mobile_core.a"
  if [[ ! -f "$IOS_DEVICE_LIB" ]]; then
    echo "Missing built static library: $IOS_DEVICE_LIB" >&2
    exit 1
  fi
  XCFRAMEWORK_ARGS+=(-library "$IOS_DEVICE_LIB")
fi
TEMP_LIPO_DIR=""
cleanup() {
  if [[ -n "$TEMP_LIPO_DIR" && -d "$TEMP_LIPO_DIR" ]]; then
    rm -rf "$TEMP_LIPO_DIR"
  fi
}
trap cleanup EXIT

if [[ "$DEVICE_ONLY" -eq 0 ]]; then
  echo "[xcframework] Building versyxdesk-mobile-core ($PROFILE) for aarch64-apple-ios-sim..."
  cargo build --locked -p versyxdesk-mobile-core --target aarch64-apple-ios-sim ${CARGO_PROFILE_ARGS[@]+"${CARGO_PROFILE_ARGS[@]}"}
  IOS_SIM_ARM64_LIB="$REPO_ROOT/target/aarch64-apple-ios-sim/$PROFILE/libversyxdesk_mobile_core.a"
  if [[ ! -f "$IOS_SIM_ARM64_LIB" ]]; then
    echo "Missing built simulator static library: $IOS_SIM_ARM64_LIB" >&2
    exit 1
  fi

  IOS_SIM_LIB="$IOS_SIM_ARM64_LIB"
  if [[ "$INCLUDE_X86_SIM" -eq 1 ]]; then
    echo "[xcframework] Building versyxdesk-mobile-core ($PROFILE) for x86_64-apple-ios..."
    cargo build --locked -p versyxdesk-mobile-core --target x86_64-apple-ios ${CARGO_PROFILE_ARGS[@]+"${CARGO_PROFILE_ARGS[@]}"}
    IOS_SIM_X86_LIB="$REPO_ROOT/target/x86_64-apple-ios/$PROFILE/libversyxdesk_mobile_core.a"
    if [[ ! -f "$IOS_SIM_X86_LIB" ]]; then
      echo "Missing built x86_64 simulator static library: $IOS_SIM_X86_LIB" >&2
      exit 1
    fi
    TEMP_LIPO_DIR="$(mktemp -d)"
    IOS_SIM_LIB="$TEMP_LIPO_DIR/libversyxdesk_mobile_core.a"
    lipo -create "$IOS_SIM_ARM64_LIB" "$IOS_SIM_X86_LIB" -output "$IOS_SIM_LIB"
  fi

  XCFRAMEWORK_ARGS+=(-library "$IOS_SIM_LIB")
fi

mkdir -p "$(dirname "$OUTPUT_XCFRAMEWORK")"
rm -rf "$OUTPUT_XCFRAMEWORK"

echo "[xcframework] Assembling static-library-only XCFramework -> $OUTPUT_XCFRAMEWORK"
xcodebuild -create-xcframework "${XCFRAMEWORK_ARGS[@]}" -output "$OUTPUT_XCFRAMEWORK"

if [[ ! -f "$OUTPUT_XCFRAMEWORK/Info.plist" ]]; then
  echo "Expected Info.plist missing inside $OUTPUT_XCFRAMEWORK" >&2
  exit 1
fi

echo "[xcframework] Verifying slices via lipo -info:"
while IFS= read -r -d '' lib; do
  lipo -info "$lib"
done < <(find "$OUTPUT_XCFRAMEWORK" -name 'libversyxdesk_mobile_core.a' -print0)

echo "[xcframework] Built VersyxDeskMobileCore.xcframework successfully."
