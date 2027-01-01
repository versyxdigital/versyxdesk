#!/usr/bin/env bash
# Installs prebuilt x86_64 debug & androidTest APKs onto a running Android emulator/device and
# executes AndroidJUnitRunner with strict exit-code and status-code validation.
#
# Intended to be invoked as a single command from `reactivecircus/android-emulator-runner@v2`
# (which executes inline `script:` blocks line-by-line under `/bin/sh -c`).
#
# Usage:
#   bash scripts/run-android-instrumented.sh [apk-staging-dir]

set -euo pipefail

APK_DIR="${1:-instrumented-apks}"

APP_APK="$(find "$APK_DIR" -name 'app-x86_64-debug.apk' | head -n 1)"
TEST_APK="$(find "$APK_DIR" -name 'app-debug-androidTest.apk' | head -n 1)"

if [[ -z "$APP_APK" || -z "$TEST_APK" ]]; then
  echo "Missing staged APK(s) in '$APK_DIR': app='$APP_APK' test='$TEST_APK'" >&2
  exit 1
fi

echo "[android-instrumented] Installing $APP_APK"
adb install -r -t "$APP_APK"

echo "[android-instrumented] Installing $TEST_APK"
adb install -r -t "$TEST_APK"

LOG_FILE="${RUNNER_TEMP:-/tmp}/android-instrumented.log"
rm -f "$LOG_FILE"

set +e
adb shell am instrument -w -r \
  digital.versyx.versyxdesk.debug.test/androidx.test.runner.AndroidJUnitRunner \
  | tee "$LOG_FILE"
INST_EXIT="${PIPESTATUS[0]}"
set -e

if [[ "$INST_EXIT" -ne 0 ]]; then
  echo "Instrumentation command exited with code $INST_EXIT" >&2
  exit 1
fi

if grep -Eq '(FAILURES!!!|INSTRUMENTATION_STATUS_CODE: -1|INSTRUMENTATION_STATUS_CODE: -2|shortMsg=Process crashed|INSTRUMENTATION_FAILED)' "$LOG_FILE"; then
  echo "Android instrumented test failures detected." >&2
  exit 1
fi

if ! grep -Eq 'OK \([0-9]+ tests?\)' "$LOG_FILE"; then
  echo "Expected 'OK (<N> test(s))' summary missing from instrumentation output." >&2
  exit 1
fi

echo "[android-instrumented] All instrumented tests passed."
