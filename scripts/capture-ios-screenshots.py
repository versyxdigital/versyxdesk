#!/usr/bin/env python3
"""
Captures sanitized, localized iOS App Store screenshots across all 12 supported locales
on an Apple iOS Simulator using VersyxDesk's `#if DEBUG` `--versyx-screenshot-mode` showcase.

Usage (macOS with Xcode Simulator):
  python3 scripts/capture-ios-screenshots.py \
      --app-path /path/to/VersyxDesk.app \
      --output-dir dist-screenshots/raw \
      --device iphone \
      --locales all \
      --english-locale en-GB
"""

from __future__ import annotations

import argparse
import json
import os
import re
import struct
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional, Tuple


BUNDLE_ID = "digital.versyx.versyxdesk"

# Canonical App Store display order (`01` .. `08`)
SCREENS: List[str] = [
    "01_live_desktop",
    "02_mission_control",
    "03_copilot_live",
    "04_copilot_thread",
    "05_session_controls",
    "06_add_pc_pairing",
    "07_file_transfers",
    "08_security_vault",
]

# Grouped capture order: keeps the single Metal RemoteSessionView alive across all 3 session
# screens (`01 -> 05 -> 07`), then transitions once to TabView (`02 -> 06 -> 08 -> 03 -> 04`).
CAPTURE_ORDER: List[str] = [
    "01_live_desktop",
    "05_session_controls",
    "07_file_transfers",
    "02_mission_control",
    "06_add_pc_pairing",
    "08_security_vault",
    "03_copilot_live",
    "04_copilot_thread",
]


@dataclass(frozen=True)
class LocaleSpec:
    bcp47: str
    apple_lang: str
    apple_locale: str
    asc_locale: str


def build_locale_specs(english_locale: str) -> List[LocaleSpec]:
    en_apple_locale = "en_US" if english_locale == "en-US" else "en_GB"
    en_asc = "en-US" if english_locale == "en-US" else "en-GB"
    return [
        LocaleSpec("en", en_asc, en_apple_locale, en_asc),
        LocaleSpec("fr", "fr-FR", "fr_FR", "fr-FR"),
        LocaleSpec("de", "de-DE", "de_DE", "de-DE"),
        LocaleSpec("es", "es-ES", "es_ES", "es-ES"),
        LocaleSpec("it", "it", "it_IT", "it"),
        LocaleSpec("pl", "pl", "pl_PL", "pl"),
        LocaleSpec("pt-BR", "pt-BR", "pt_BR", "pt-BR"),
        LocaleSpec("ru", "ru", "ru_RU", "ru"),
        LocaleSpec("uk", "uk", "uk_UA", "uk"),
        LocaleSpec("ja", "ja", "ja_JP", "ja"),
        LocaleSpec("zh-CN", "zh-Hans", "zh_CN", "zh-Hans"),
        LocaleSpec("ko", "ko", "ko_KR", "ko"),
    ]


def run_cmd(cmd: List[str], check: bool = True, capture: bool = True) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(
            cmd,
            check=check,
            text=True,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE if capture else None,
        )
    except subprocess.CalledProcessError as err:
        sys.stderr.write(f"[capture] Command failed ({err.returncode}): {' '.join(cmd)}\n")
        if err.stdout:
            sys.stderr.write(f"[capture] stdout: {err.stdout.strip()}\n")
        if err.stderr:
            sys.stderr.write(f"[capture] stderr: {err.stderr.strip()}\n")
        raise


def select_simulator(device_class: str) -> Tuple[str, str, str]:
    raw = run_cmd(["xcrun", "simctl", "list", "devices", "available", "-j"]).stdout
    data = json.loads(raw)
    candidates = []
    for runtime, devices in data.get("devices", {}).items():
        m = re.search(r"SimRuntime\.iOS-(\d+)-(\d+)", runtime)
        if not m:
            continue
        ver = (int(m.group(1)), int(m.group(2)))
        for dev in devices:
            if not dev.get("isAvailable", False):
                continue
            name = dev.get("name", "")
            udid = dev.get("udid", "")
            if not udid:
                continue
            if device_class == "iphone":
                if "iPhone" not in name:
                    continue
                # Prefer 6.9"/6.7" Pro Max models (1320x2868 / 1290x2796 — App Store primary slot).
                model_num = 0
                mn = re.search(r"iPhone\s+(\d+)", name)
                if mn:
                    model_num = int(mn.group(1))
                if "Pro Max" in name:
                    tier = 4
                elif "Plus" in name:
                    tier = 3
                elif "Pro" in name:
                    tier = 2
                elif "SE" in name:
                    tier = 0
                else:
                    tier = 1
                candidates.append((ver, tier, model_num, name, udid))
            elif device_class == "ipad":
                if "iPad" not in name:
                    continue
                # Prefer 13-inch / 12.9-inch iPad Pro (2064x2752 / 2048x2732).
                if "iPad Pro" in name and ("13-inch" in name or "12.9-inch" in name):
                    tier = 4
                elif "iPad Pro" in name:
                    tier = 3
                elif "iPad Air" in name and "13-inch" in name:
                    tier = 2
                else:
                    tier = 1
                candidates.append((ver, tier, 0, name, udid))

    if not candidates:
        raise RuntimeError(f"No available iOS Simulator found for device class '{device_class}'.")
    candidates.sort(reverse=True)
    ver, _, _, name, udid = candidates[0]
    return udid, name, f"iOS {ver[0]}.{ver[1]}"


def read_png_info(png_path: Path) -> Tuple[int, int, int]:
    """Returns `(width, height, color_type)` from PNG IHDR."""
    data = png_path.read_bytes()
    if len(data) < 26 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise RuntimeError(f"Invalid PNG output: {png_path}")
    width, height = struct.unpack(">II", data[16:24])
    color_type = data[25]
    return width, height, color_type


def strip_png_alpha_to_rgb(png_path: Path) -> None:
    """Ensures `png_path` is an opaque 24-bit RGB PNG (color type 2) as required by App Store Connect."""
    _, _, color_type = read_png_info(png_path)
    if color_type == 2:
        return
    try:
        from PIL import Image

        with Image.open(png_path) as im:
            rgb = Image.new("RGB", im.size, (0, 0, 0))
            if im.mode in ("RGBA", "LA") or (im.mode == "P" and "transparency" in im.info):
                rgba = im.convert("RGBA")
                rgb.paste(rgba, mask=rgba.split()[3])
            else:
                rgb = im.convert("RGB")
            tmp = png_path.with_suffix(".rgb.png")
            rgb.save(tmp, format="PNG", compress_level=3)
            os.replace(tmp, png_path)
    except ImportError:
        # macOS fallback if Pillow isn't installed in the calling Python interpreter
        run_cmd(["sips", "-s", "format", "png", "-s", "hasAlpha", "no", str(png_path)], check=True)
    _, _, verified_ct = read_png_info(png_path)
    if verified_ct in (4, 6):
        raise RuntimeError(f"Failed to strip alpha channel from {png_path} (color_type={verified_ct})")


def atomic_write_json(path: Path, obj: dict) -> None:
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(obj), encoding="utf-8")
    os.replace(tmp, path)


def wait_for_ready(ready_path: Path, expected_screen: str, expected_locale: str, expected_seq: int, timeout_s: float) -> None:
    deadline = time.monotonic() + timeout_s
    last_payload = None
    while time.monotonic() < deadline:
        if ready_path.exists():
            try:
                payload = json.loads(ready_path.read_text(encoding="utf-8"))
                last_payload = payload
                if (
                    payload.get("screen") == expected_screen
                    and payload.get("locale") == expected_locale
                    and payload.get("seq") == expected_seq
                ):
                    return
            except (OSError, json.JSONDecodeError):
                pass
        time.sleep(0.08)
    raise TimeoutError(
        f"Timed out waiting for screenshot ready ({expected_locale}/{expected_screen}, seq={expected_seq}). "
        f"Last ready file: {last_payload}"
    )


def boot_and_configure_simulator(udid: str, device_class: str) -> None:
    run_cmd(["xcrun", "simctl", "boot", udid], check=False)
    run_cmd(["xcrun", "simctl", "bootstatus", udid, "-b"], check=True)
    run_cmd(["xcrun", "simctl", "ui", udid, "appearance", "dark"], check=False)
    status_cmd = [
        "xcrun",
        "simctl",
        "status_bar",
        udid,
        "override",
        "--time",
        "9:41",
        "--dataNetwork",
        "wifi",
        "--wifiMode",
        "active",
        "--wifiBars",
        "3",
        "--batteryState",
        "charged",
        "--batteryLevel",
        "100",
    ]
    if device_class == "iphone":
        status_cmd.extend(["--cellularMode", "active", "--cellularBars", "4"])
    run_cmd(status_cmd, check=True)


def verify_live_desktop_not_blank(png_path: Path) -> None:
    """Verifies the middle Metal desktop band (42%..65% Y) actually rendered the workstation UI
    rather than an empty black frame from a missed initial keyframe."""
    try:
        from PIL import Image, ImageStat
    except ImportError:
        return
    with Image.open(png_path) as im:
        w, h = im.size
        crop = im.crop((int(w * 0.12), int(h * 0.42), int(w * 0.88), int(h * 0.65))).convert("L")
        mean = ImageStat.Stat(crop).mean[0]
        if mean < 8.0:
            raise RuntimeError(
                f"{png_path.name} Metal desktop band appears blank/black (mean luminance {mean:.1f} < 8.0)"
            )


def dump_recent_crash_reports() -> None:
    diag_dir = Path.home() / "Library" / "Logs" / "DiagnosticReports"
    if not diag_dir.is_dir():
        return
    reports = sorted(
        (p for p in diag_dir.iterdir() if "VersyxDesk" in p.name),
        key=lambda p: p.stat().st_mtime,
        reverse=True,
    )
    if not reports:
        return
    latest = reports[0]
    sys.stderr.write(f"[capture] Latest DiagnosticReport: {latest.name}\n")
    try:
        snippet = latest.read_text(encoding="utf-8", errors="replace")[:2400]
        sys.stderr.write(snippet + "\n")
    except OSError:
        pass


def capture_locale_once(
    udid: str,
    spec: LocaleSpec,
    cmd_path: Path,
    ready_path: Path,
    locale_dir: Path,
) -> Tuple[List[str], Optional[Tuple[int, int]]]:
    run_cmd(["xcrun", "simctl", "terminate", udid, BUNDLE_ID], check=False)
    time.sleep(0.5)
    for p in (cmd_path, ready_path):
        if p.exists():
            p.unlink()

    launch_cmd = [
        "xcrun",
        "simctl",
        "launch",
        udid,
        BUNDLE_ID,
        "-AppleLanguages",
        f"({spec.apple_lang})",
        "-AppleLocale",
        spec.apple_locale,
        "--versyx-screenshot-mode",
        "--versyx-screenshot-locale",
        spec.bcp47,
        "--versyx-screenshot-screen",
        CAPTURE_ORDER[0],
    ]
    run_cmd(launch_cmd, check=True)

    locale_dir.mkdir(parents=True, exist_ok=True)
    recorded_dims: Optional[Tuple[int, int]] = None

    for idx, screen in enumerate(CAPTURE_ORDER):
        s_t0 = time.monotonic()
        if idx > 0:
            atomic_write_json(cmd_path, {"screen": screen, "seq": idx})
        wait_for_ready(
            ready_path,
            expected_screen=screen,
            expected_locale=spec.bcp47,
            expected_seq=idx,
            timeout_s=60.0 if idx == 0 else 35.0,
        )
        time.sleep(0.25)

        out_png = locale_dir / f"{screen}.png"
        run_cmd(
            ["xcrun", "simctl", "io", udid, "screenshot", "--type=png", "--mask=ignored", str(out_png)],
            check=True,
        )
        strip_png_alpha_to_rgb(out_png)
        w, h, _ = read_png_info(out_png)
        if screen == "01_live_desktop":
            verify_live_desktop_not_blank(out_png)
        if recorded_dims is None:
            recorded_dims = (w, h)
        print(f"[capture]     {spec.asc_locale}/{screen}.png ({w}x{h}, {time.monotonic() - s_t0:.1f}s)", flush=True)

    return [f"{s}.png" for s in SCREENS], recorded_dims


def capture_device_screenshots(
    device_class: str,
    app_path: Path,
    output_dir: Path,
    selected_locales: List[LocaleSpec],
) -> dict:
    udid, sim_name, sim_os = select_simulator(device_class)
    print(f"[capture] Selected {device_class} simulator: {sim_name} ({sim_os}, {udid})", flush=True)

    boot_and_configure_simulator(udid, device_class)
    run_cmd(["xcrun", "simctl", "uninstall", udid, BUNDLE_ID], check=False)
    run_cmd(["xcrun", "simctl", "install", udid, str(app_path)], check=True)

    container = run_cmd(["xcrun", "simctl", "get_app_container", udid, BUNDLE_ID, "data"]).stdout.strip()
    tmp_dir = Path(container) / "tmp"
    tmp_dir.mkdir(parents=True, exist_ok=True)
    cmd_path = tmp_dir / "versyx-screenshot-cmd.json"
    ready_path = tmp_dir / "versyx-screenshot-ready.json"

    device_out = output_dir / device_class
    device_out.mkdir(parents=True, exist_ok=True)

    recorded_dims: Optional[Tuple[int, int]] = None
    locale_results: Dict[str, List[str]] = {}

    try:
        for spec in selected_locales:
            t0 = time.monotonic()
            print(f"[capture] Locale {spec.bcp47} -> ASC '{spec.asc_locale}' ...", flush=True)
            locale_dir = device_out / spec.asc_locale

            captured_files: List[str] = []
            max_attempts = 2
            for attempt in range(1, max_attempts + 1):
                try:
                    captured_files, dims = capture_locale_once(udid, spec, cmd_path, ready_path, locale_dir)
                    if dims is not None and recorded_dims is None:
                        recorded_dims = dims
                    break
                except Exception as exc:
                    sys.stderr.write(
                        f"[capture] Attempt {attempt}/{max_attempts} failed for {spec.asc_locale}: {exc}\n"
                    )
                    dump_recent_crash_reports()
                    if attempt == max_attempts:
                        raise
                    run_cmd(["xcrun", "simctl", "terminate", udid, BUNDLE_ID], check=False)
                    time.sleep(2.0)

            elapsed = time.monotonic() - t0
            locale_results[spec.asc_locale] = captured_files
            print(
                f"[capture]   {spec.asc_locale}: {len(captured_files)} screens "
                f"({recorded_dims[0]}x{recorded_dims[1]}) in {elapsed:.1f}s",
                flush=True,
            )
    finally:
        run_cmd(["xcrun", "simctl", "terminate", udid, BUNDLE_ID], check=False)
        run_cmd(["xcrun", "simctl", "status_bar", udid, "clear"], check=False)
        run_cmd(["xcrun", "simctl", "shutdown", udid], check=False)

    return {
        "device_class": device_class,
        "simulator_name": sim_name,
        "simulator_os": sim_os,
        "width": recorded_dims[0] if recorded_dims else 0,
        "height": recorded_dims[1] if recorded_dims else 0,
        "screens": SCREENS,
        "locales": locale_results,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Capture 12-locale iOS Simulator screenshots for VersyxDesk.")
    parser.add_argument("--app-path", required=True, help="Path to built Debug iphonesimulator VersyxDesk.app")
    parser.add_argument("--output-dir", required=True, help="Output directory for raw PNG screenshots")
    parser.add_argument("--device", choices=["iphone", "ipad", "both"], default="iphone")
    parser.add_argument(
        "--locales",
        default="all",
        help="Comma-separated BCP-47 locale list (e.g. 'en,fr,ja') or 'all' for all 12 locales",
    )
    parser.add_argument("--english-locale", choices=["en-GB", "en-US"], default="en-GB")
    args = parser.parse_args()

    app_path = Path(args.app_path).resolve()
    if not app_path.is_dir():
        sys.exit(f"Built app bundle not found at '{app_path}'")

    all_specs = build_locale_specs(args.english_locale)
    if args.locales.strip().lower() == "all":
        selected = all_specs
    else:
        wanted = [t.strip().lower() for t in args.locales.split(",") if t.strip()]
        selected = []
        for token in wanted:
            match = next(
                (s for s in all_specs if s.bcp47.lower() == token or s.asc_locale.lower() == token),
                None,
            )
            if not match:
                valid = ", ".join(s.bcp47 for s in all_specs)
                sys.exit(f"Unknown locale '{token}'. Valid locales: {valid}")
            if match not in selected:
                selected.append(match)
        if not selected:
            sys.exit("No locales selected.")

    out_dir = Path(args.output_dir).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    device_classes = ["iphone", "ipad"] if args.device == "both" else [args.device]
    manifest = {
        "english_locale": args.english_locale,
        "devices": {},
    }
    for dev_class in device_classes:
        manifest["devices"][dev_class] = capture_device_screenshots(
            device_class=dev_class,
            app_path=app_path,
            output_dir=out_dir,
            selected_locales=selected,
        )

    manifest_path = out_dir / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2, ensure_ascii=False), encoding="utf-8")
    print(f"[capture] Wrote manifest -> {manifest_path}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
