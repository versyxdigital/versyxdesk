#!/usr/bin/env bash
# Deterministically generates Swift and Kotlin UniFFI bindings from `versyxdesk-mobile-core`.
# Usage:
#   scripts/generate-mobile-bindings.sh [--profile debug|release] [--swift-out DIR] [--kotlin-out DIR] [--skip-build]

set -euo pipefail

PROFILE="debug"
SWIFT_OUT=""
KOTLIN_OUT=""
SKIP_BUILD=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --profile)
      PROFILE="${2:?--profile requires a value (debug|release)}"
      shift 2
      ;;
    --swift-out)
      SWIFT_OUT="${2:?--swift-out requires a directory path}"
      shift 2
      ;;
    --kotlin-out)
      KOTLIN_OUT="${2:?--kotlin-out requires a directory path}"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      sed -n '2,4p' "$0"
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

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

if [[ -z "$SWIFT_OUT" ]]; then
  SWIFT_OUT="$REPO_ROOT/mobile/ios/Generated"
fi
if [[ -z "$KOTLIN_OUT" ]]; then
  KOTLIN_OUT="$REPO_ROOT/mobile/android/app/src/main/java"
fi

export CARGO_INCREMENTAL=0
cd "$REPO_ROOT"

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "[uniffi] Building versyxdesk-mobile-core ($PROFILE)..."
  if [[ "$PROFILE" == "release" ]]; then
    cargo build --locked -p versyxdesk-mobile-core --release
  else
    cargo build --locked -p versyxdesk-mobile-core
  fi
fi

TARGET_DIR="$REPO_ROOT/target/$PROFILE"
LIB_PATH=""
for candidate in \
  "$TARGET_DIR/libversyxdesk_mobile_core.dylib" \
  "$TARGET_DIR/libversyxdesk_mobile_core.so" \
  "$TARGET_DIR/versyxdesk_mobile_core.dll"; do
  if [[ -f "$candidate" ]]; then
    LIB_PATH="$candidate"
    break
  fi
done

if [[ -z "$LIB_PATH" ]]; then
  echo "Could not locate built versyxdesk_mobile_core shared library in $TARGET_DIR" >&2
  exit 1
fi

mkdir -p "$SWIFT_OUT" "$KOTLIN_OUT"
rm -f "$SWIFT_OUT"/versyxdesk_mobile_core*
rm -rf "$KOTLIN_OUT/uniffi/versyxdesk_mobile_core"

echo "[uniffi] Generating Swift bindings -> $SWIFT_OUT"
cargo run --locked -p versyxdesk-mobile-core --features cli --bin uniffi-bindgen -- \
  generate --library "$LIB_PATH" --language swift --out-dir "$SWIFT_OUT"

echo "[uniffi] Generating Kotlin bindings -> $KOTLIN_OUT"
cargo run --locked -p versyxdesk-mobile-core --features cli --bin uniffi-bindgen -- \
  generate --library "$LIB_PATH" --language kotlin --out-dir "$KOTLIN_OUT"

SWIFT_FILE="$SWIFT_OUT/versyxdesk_mobile_core.swift"
KOTLIN_FILE="$KOTLIN_OUT/uniffi/versyxdesk_mobile_core/versyxdesk_mobile_core.kt"
if [[ ! -f "$SWIFT_FILE" || ! -f "$KOTLIN_FILE" ]]; then
  echo "Expected Swift or Kotlin generated binding file is missing." >&2
  exit 1
fi

echo "[uniffi] Generated Swift and Kotlin bindings successfully."
