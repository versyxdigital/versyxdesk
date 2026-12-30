#!/usr/bin/env bash
# Deterministically generates Swift and/or Kotlin UniFFI bindings from `versyxdesk-mobile-core`.
# Usage:
#   scripts/generate-mobile-bindings.sh [--profile debug|release] [--swift-out DIR] [--kotlin-out DIR] [--swift-only|--kotlin-only] [--skip-build]

set -euo pipefail

PROFILE="debug"
SWIFT_OUT=""
KOTLIN_OUT=""
SKIP_BUILD=0
GEN_SWIFT=1
GEN_KOTLIN=1
SWIFT_ONLY=0
KOTLIN_ONLY=0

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
    --swift-only)
      SWIFT_ONLY=1
      shift
      ;;
    --kotlin-only)
      KOTLIN_ONLY=1
      shift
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

if [[ "$SWIFT_ONLY" -eq 1 && "$KOTLIN_ONLY" -eq 1 ]]; then
  echo "Cannot pass both --swift-only and --kotlin-only." >&2
  exit 2
fi
if [[ "$SWIFT_ONLY" -eq 1 ]]; then
  GEN_SWIFT=1
  GEN_KOTLIN=0
elif [[ "$KOTLIN_ONLY" -eq 1 ]]; then
  GEN_SWIFT=0
  GEN_KOTLIN=1
fi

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

if [[ "$GEN_SWIFT" -eq 1 ]]; then
  mkdir -p "$SWIFT_OUT"
  rm -f "$SWIFT_OUT"/versyxdesk_mobile_core*
  echo "[uniffi] Generating Swift bindings -> $SWIFT_OUT"
  cargo run --locked -p versyxdesk-mobile-core --features cli --bin uniffi-bindgen -- \
    generate --library "$LIB_PATH" --language swift --out-dir "$SWIFT_OUT"
  SWIFT_FILE="$SWIFT_OUT/versyxdesk_mobile_core.swift"
  if [[ ! -f "$SWIFT_FILE" ]]; then
    echo "Expected Swift generated binding file is missing: $SWIFT_FILE" >&2
    exit 1
  fi
fi

if [[ "$GEN_KOTLIN" -eq 1 ]]; then
  mkdir -p "$KOTLIN_OUT"
  rm -rf "$KOTLIN_OUT/uniffi/versyxdesk_mobile_core"
  echo "[uniffi] Generating Kotlin bindings -> $KOTLIN_OUT"
  cargo run --locked -p versyxdesk-mobile-core --features cli --bin uniffi-bindgen -- \
    generate --library "$LIB_PATH" --language kotlin --out-dir "$KOTLIN_OUT"
  KOTLIN_FILE="$KOTLIN_OUT/uniffi/versyxdesk_mobile_core/versyxdesk_mobile_core.kt"
  if [[ ! -f "$KOTLIN_FILE" ]]; then
    echo "Expected Kotlin generated binding file is missing: $KOTLIN_FILE" >&2
    exit 1
  fi
fi

echo "[uniffi] Generated requested UniFFI bindings successfully."
