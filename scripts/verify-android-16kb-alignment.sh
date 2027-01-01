#!/usr/bin/env bash
# Verifies Android 15+ (targetSdk 35) 16 KB ELF page-size alignment across .apk, .aab, and .so artifacts.
#
# Checks enforced:
#   1. Every .apk / .aab archive packages `libversyxdesk_mobile_core.so`, `libversyx_oboe.so`, and
#      `libjnidispatch.so`.
#   2. Every bundled `.so` inside every archive (or passed directly) has all ELF PT_LOAD program
#      headers aligned to >= 16384 bytes (0x4000).
#   3. Every `lib/*/*.so` entry inside an `.apk` is stored uncompressed (`ZIP_STORED`) and begins
#      at a 16 KB-aligned byte offset (`data_offset % 16384 == 0`) so Android can mmap it directly.
#
# Usage:
#   bash scripts/verify-android-16kb-alignment.sh <path.apk|path.aab|path.so> [...]

set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <path.apk|path.aab|path.so> [...]" >&2
  exit 2
fi

find_readelf() {
  local candidate=""
  if [[ -n "${ANDROID_NDK_HOME:-}" ]]; then
    for candidate in "${ANDROID_NDK_HOME}"/toolchains/llvm/prebuilt/*/bin/llvm-readelf; do
      if [[ -x "$candidate" ]]; then
        echo "$candidate"
        return 0
      fi
    done
  fi
  if [[ -n "${ANDROID_HOME:-}" ]]; then
    for candidate in "${ANDROID_HOME}"/ndk/*/toolchains/llvm/prebuilt/*/bin/llvm-readelf; do
      if [[ -x "$candidate" ]]; then
        echo "$candidate"
        return 0
      fi
    done
  fi
  if command -v llvm-readelf >/dev/null 2>&1; then
    command -v llvm-readelf
    return 0
  fi
  if command -v readelf >/dev/null 2>&1; then
    command -v readelf
    return 0
  fi
  echo "ERROR: Neither llvm-readelf (Android NDK) nor readelf was found in PATH." >&2
  exit 1
}

READELF_BIN="$(find_readelf)"
export READELF_BIN

python3 - "$@" <<'PYEOF'
import os
import re
import struct
import subprocess
import sys
import tempfile
import zipfile

MIN_ALIGN = 16384  # 0x4000 (16 KB)
REQUIRED_LIBS = ("libversyxdesk_mobile_core.so", "libversyx_oboe.so", "libjnidispatch.so")
READELF_BIN = os.environ["READELF_BIN"]


def parse_alignment_value(token: str) -> int:
    token = token.strip()
    if token.lower().startswith("0x"):
        return int(token, 16)
    return int(token, 10)


def verify_elf_so(so_path: str, label: str) -> list[str]:
    errors: list[str] = []
    proc = subprocess.run(
        [READELF_BIN, "-lW", so_path],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        errors.append(f"{label}: {READELF_BIN} failed (rc={proc.returncode}): {proc.stderr.strip()}")
        return errors

    load_count = 0
    for raw_line in proc.stdout.splitlines():
        line = raw_line.strip()
        if not re.match(r"^LOAD\s+", line):
            continue
        load_count += 1
        parts = line.split()
        align_token = parts[-1]
        try:
            align = parse_alignment_value(align_token)
        except ValueError:
            errors.append(f"{label}: could not parse PT_LOAD alignment token '{align_token}' in: {line}")
            continue
        if align < MIN_ALIGN:
            errors.append(
                f"{label}: PT_LOAD segment #{load_count} has Align={align} (0x{align:x}) < 16384 (0x4000)"
            )

    if load_count == 0:
        errors.append(f"{label}: no ELF PT_LOAD segments found")
    return errors


def compute_zip_data_offset(fh, zinfo: zipfile.ZipInfo) -> int:
    fh.seek(zinfo.header_offset)
    local_header = fh.read(30)
    if len(local_header) != 30 or local_header[:4] != b"PK\x03\x04":
        raise ValueError(f"invalid ZIP local file header at offset {zinfo.header_offset}")
    name_len, extra_len = struct.unpack("<HH", local_header[26:30])
    return zinfo.header_offset + 30 + name_len + extra_len


def verify_archive(archive_path: str) -> list[str]:
    errors: list[str] = []
    is_apk = archive_path.lower().endswith(".apk")
    with zipfile.ZipFile(archive_path, "r") as zf:
        so_entries = [zi for zi in zf.infolist() if zi.filename.endswith(".so")]
        if not so_entries:
            return [f"{archive_path}: archive contains zero .so native libraries"]

        basenames = {os.path.basename(zi.filename) for zi in so_entries}
        for req in REQUIRED_LIBS:
            if req not in basenames:
                errors.append(f"{archive_path}: missing required native library '{req}'")

        with tempfile.TemporaryDirectory(prefix="versyx-16kb-") as tmpdir:
            with open(archive_path, "rb") as raw_fh:
                for zi in so_entries:
                    label = f"{os.path.basename(archive_path)}!{zi.filename}"
                    if is_apk and zi.filename.startswith("lib/"):
                        if zi.compress_type != zipfile.ZIP_STORED:
                            errors.append(
                                f"{label}: APK native library is compressed (type={zi.compress_type}); "
                                "expected uncompressed ZIP_STORED (jniLibs.useLegacyPackaging = false)"
                            )
                        else:
                            data_offset = compute_zip_data_offset(raw_fh, zi)
                            if data_offset % MIN_ALIGN != 0:
                                errors.append(
                                    f"{label}: APK payload offset {data_offset} (0x{data_offset:x}) "
                                    f"is not 16 KB aligned (remainder {data_offset % MIN_ALIGN})"
                                )

                    out_path = os.path.join(tmpdir, zi.filename.replace("/", "_"))
                    with zf.open(zi, "r") as src, open(out_path, "wb") as dst:
                        dst.write(src.read())
                    errors.extend(verify_elf_so(out_path, label))

    if not errors:
        kind = "APK (ELF PT_LOAD >= 16 KB + uncompressed 16 KB ZIP offset)" if is_apk else "AAB (ELF PT_LOAD >= 16 KB)"
        print(f"PASS: {archive_path} — verified {len(so_entries)} .so entries [{kind}]")
    return errors


def main() -> int:
    all_errors: list[str] = []
    for target in sys.argv[1:]:
        if not os.path.isfile(target):
            all_errors.append(f"{target}: file not found")
            continue
        lower = target.lower()
        if lower.endswith(".apk") or lower.endswith(".aab"):
            all_errors.extend(verify_archive(target))
        elif lower.endswith(".so"):
            errs = verify_elf_so(target, target)
            if not errs:
                print(f"PASS: {target} — ELF PT_LOAD Align >= 16 KB")
            all_errors.extend(errs)
        else:
            all_errors.append(f"{target}: unsupported file extension (expected .apk, .aab, or .so)")

    if all_errors:
        print("\n16 KB Android alignment verification FAILED:", file=sys.stderr)
        for err in all_errors:
            print(f"  - {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
PYEOF
