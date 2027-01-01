#!/usr/bin/env python3
"""
Uploads localized iOS screenshots directly to App Store Connect via Apple's official
App Store Connect REST API v1 using an App Store Connect API Key (.p8, Key ID, Issuer ID).

Zero third-party Python dependencies required when `openssl` is available (also supports
`cryptography` natively if installed). Works in GitHub Actions (macOS/Linux) and locally on Windows.

Usage:
  python3 scripts/upload-appstore-screenshots.py \
      --screenshots-dir dist-screenshots/framed \
      --bundle-id digital.versyx.versyxdesk \
      --key-id "$APP_STORE_CONNECT_API_KEY_ID" \
      --issuer-id "$APP_STORE_CONNECT_ISSUER_ID" \
      --key-file "$HOME/.appstoreconnect/private_keys/AuthKey_KEY.p8" \
      [--version 0.3.0] \
      [--dry-run]
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple


API_BASE = "https://api.appstoreconnect.apple.com"
EDITABLE_VERSION_STATE_PRIORITY = {
    "PREPARE_FOR_SUBMISSION": 0,
    "DEVELOPER_REJECTED": 1,
    "REJECTED": 2,
    "METADATA_REJECTED": 3,
}
EDITABLE_VERSION_STATES = set(EDITABLE_VERSION_STATE_PRIORITY.keys())

DEVICE_DISPLAY_TYPES: Dict[str, List[str]] = {
    # Apple's App Store Connect API accepts 1320x2868 & 1290x2796 under APP_IPHONE_67 (and APP_IPHONE_69 if enabled).
    "iphone": ["APP_IPHONE_67", "APP_IPHONE_69"],
    "ipad": ["APP_IPAD_PRO_3GEN_129"],
}


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def der_ecdsa_to_raw_rs(der: bytes, size: int = 32) -> bytes:
    """Converts an ASN.1 DER-encoded ECDSA signature (`SEQUENCE { INTEGER r, INTEGER s }`) to raw `r || s`."""
    idx = 0
    if len(der) < 8 or der[idx] != 0x30:
        raise ValueError("Invalid DER ECDSA signature header")
    idx += 1
    seq_len = der[idx]
    idx += 1
    if seq_len & 0x80:
        nbytes = seq_len & 0x7F
        if nbytes == 0 or idx + nbytes > len(der):
            raise ValueError("Truncated DER SEQUENCE length")
        idx += nbytes

    parts: List[bytes] = []
    for _ in range(2):
        if idx + 2 > len(der) or der[idx] != 0x02:
            raise ValueError("Invalid DER INTEGER tag in ECDSA signature")
        idx += 1
        ilen = der[idx]
        idx += 1
        if ilen & 0x80:
            nbytes = ilen & 0x7F
            if nbytes == 0 or idx + nbytes > len(der):
                raise ValueError("Truncated DER INTEGER length")
            ilen = int.from_bytes(der[idx : idx + nbytes], "big")
            idx += nbytes
        if idx + ilen > len(der):
            raise ValueError("Truncated DER INTEGER value")
        val = der[idx : idx + ilen]
        idx += ilen
        val = val.lstrip(b"\x00")
        if len(val) > size:
            raise ValueError(f"ECDSA coordinate too large ({len(val)} > {size})")
        parts.append(val.rjust(size, b"\x00"))
    return parts[0] + parts[1]


def sign_es256(signing_input: bytes, key_path: Path) -> bytes:
    try:
        from cryptography.hazmat.primitives import hashes, serialization
        from cryptography.hazmat.primitives.asymmetric import ec

        private_key = serialization.load_pem_private_key(key_path.read_bytes(), password=None)
        der_sig = private_key.sign(signing_input, ec.ECDSA(hashes.SHA256()))
        return der_ecdsa_to_raw_rs(der_sig, size=32)
    except ImportError:
        pass

    proc = subprocess.run(
        ["openssl", "dgst", "-sha256", "-sign", str(key_path), "-binary"],
        input=signing_input,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"ES256 JWT signing failed (install `cryptography` or ensure `openssl` is on PATH): "
            f"{proc.stderr.decode('utf-8', errors='replace').strip()}"
        )
    return der_ecdsa_to_raw_rs(proc.stdout, size=32)


def make_asc_jwt(key_id: str, issuer_id: str, key_path: Path, ttl_seconds: int = 1080) -> str:
    now = int(time.time())
    header = {"alg": "ES256", "kid": key_id, "typ": "JWT"}
    payload = {
        "iss": issuer_id,
        "iat": now - 10,
        "exp": now + ttl_seconds,
        "aud": "appstoreconnect-v1",
    }
    signing_input = f"{b64url(json.dumps(header, separators=(',', ':')).encode())}.{b64url(json.dumps(payload, separators=(',', ':')).encode())}".encode("ascii")
    sig = sign_es256(signing_input, key_path)
    return f"{signing_input.decode('ascii')}.{b64url(sig)}"


class AscApiError(RuntimeError):
    def __init__(self, status: int, body: str):
        self.status = status
        self.body = body
        super().__init__(f"App Store Connect API HTTP {status}: {body}")


class AscClient:
    def __init__(self, key_id: str, issuer_id: str, key_path: Path):
        self.key_id = key_id
        self.issuer_id = issuer_id
        self.key_path = key_path
        self._token: Optional[str] = None
        self._token_exp: float = 0.0

    def _bearer(self) -> str:
        now = time.monotonic()
        if not self._token or now >= self._token_exp:
            self._token = make_asc_jwt(self.key_id, self.issuer_id, self.key_path)
            self._token_exp = now + 900.0
        return self._token

    def request(self, method: str, path: str, body: Optional[dict] = None) -> Any:
        url = path if path.startswith("http") else f"{API_BASE}{path}"
        data = json.dumps(body).encode("utf-8") if body is not None else None
        max_attempts = 4
        for attempt in range(max_attempts):
            headers = {
                "Authorization": f"Bearer {self._bearer()}",
                "Accept": "application/json",
            }
            if data is not None:
                headers["Content-Type"] = "application/json"
            req = urllib.request.Request(url, data=data, headers=headers, method=method)
            try:
                with urllib.request.urlopen(req, timeout=60) as resp:
                    raw = resp.read()
                    if not raw:
                        return None
                    return json.loads(raw.decode("utf-8"))
            except urllib.error.HTTPError as err:
                err_body = err.read().decode("utf-8", errors="replace")
                if err.code in (429, 500, 502, 503, 504) and attempt + 1 < max_attempts:
                    retry_after = err.headers.get("Retry-After") if err.headers else None
                    delay = float(retry_after) if (retry_after and retry_after.isdigit()) else (2.0 ** attempt)
                    time.sleep(min(delay, 30.0))
                    continue
                raise AscApiError(err.code, err_body) from err
        raise RuntimeError(f"Exhausted retries for {method} {url}")

    def get_all(self, path: str) -> List[dict]:
        items: List[dict] = []
        next_url: Optional[str] = path
        while next_url:
            resp = self.request("GET", next_url)
            items.extend(resp.get("data", []))
            next_url = resp.get("links", {}).get("next")
        return items


def upload_chunk(op: dict, file_bytes: bytes) -> None:
    method = op.get("method", "PUT")
    url = op["url"]
    offset = int(op.get("offset", 0))
    length = int(op.get("length", len(file_bytes) - offset))
    chunk = file_bytes[offset : offset + length]
    headers = {h["name"]: h["value"] for h in op.get("requestHeaders", [])}
    # IMPORTANT: Do NOT attach the App Store Connect Bearer token to pre-signed blobstore URLs!
    req = urllib.request.Request(url, data=chunk, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
            _ = resp.read()
    except urllib.error.HTTPError as err:
        err_body = err.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"Chunk upload failed (HTTP {err.code}): {err_body}") from err


def find_or_create_screenshot_set(
    client: AscClient,
    localization_id: str,
    device_class: str,
    dry_run: bool,
) -> Tuple[Optional[str], str]:
    existing_sets = client.get_all(f"/v1/appStoreVersionLocalizations/{localization_id}/appScreenshotSets?limit=50")
    candidates = DEVICE_DISPLAY_TYPES[device_class]

    for display_type in candidates:
        for s in existing_sets:
            if s.get("attributes", {}).get("screenshotDisplayType") == display_type:
                return s["id"], display_type

    if dry_run:
        return None, candidates[0]

    last_err: Optional[Exception] = None
    for display_type in candidates:
        try:
            created = client.request(
                "POST",
                "/v1/appScreenshotSets",
                body={
                    "data": {
                        "type": "appScreenshotSets",
                        "attributes": {"screenshotDisplayType": display_type},
                        "relationships": {
                            "appStoreVersionLocalization": {
                                "data": {
                                    "type": "appStoreVersionLocalizations",
                                    "id": localization_id,
                                }
                            }
                        },
                    }
                },
            )
            return created["data"]["id"], display_type
        except AscApiError as err:
            last_err = err
            if err.status in (400, 409):
                continue
            raise
    raise RuntimeError(f"Could not create appScreenshotSet for {device_class}: {last_err}")


def validate_appstore_pngs(pngs: List[Path], label: str) -> None:
    """Pre-flight PNG validation (header, dimensions, opaque RGB without alpha, <= 10 files)
    executed strictly BEFORE deleting any existing screenshots in App Store Connect."""
    if not pngs:
        raise ValueError(f"{label}: no PNG files found")
    if len(pngs) > 10:
        raise ValueError(f"{label}: found {len(pngs)} PNGs, exceeding Apple's 10-screenshot set limit")
    for p in pngs:
        raw = p.read_bytes()
        if len(raw) < 26 or raw[:8] != b"\x89PNG\r\n\x1a\n" or raw[12:16] != b"IHDR":
            raise ValueError(f"{label}/{p.name}: not a valid PNG file")
        w, h = struct.unpack(">II", raw[16:24])
        color_type = raw[25]
        if w <= 0 or h <= 0:
            raise ValueError(f"{label}/{p.name}: invalid dimensions {w}x{h}")
        if color_type in (4, 6):
            raise ValueError(
                f"{label}/{p.name}: contains an alpha channel (PNG color_type={color_type}), "
                f"which App Store Connect rejects. Strip alpha to opaque 24-bit RGB first."
            )


def upload_one_screenshot(client: AscClient, set_id: str, png_path: Path) -> str:
    raw = png_path.read_bytes()
    md5_hex = hashlib.md5(raw).hexdigest()

    reserved = client.request(
        "POST",
        "/v1/appScreenshots",
        body={
            "data": {
                "type": "appScreenshots",
                "attributes": {
                    "fileSize": len(raw),
                    "fileName": png_path.name,
                },
                "relationships": {
                    "appScreenshotSet": {
                        "data": {"type": "appScreenshotSets", "id": set_id}
                    }
                },
            }
        },
    )
    shot_id = reserved["data"]["id"]
    try:
        ops = reserved["data"]["attributes"].get("uploadOperations", [])
        if not ops:
            raise RuntimeError(f"App Store Connect returned no uploadOperations for {png_path.name}")

        for op in ops:
            upload_chunk(op, raw)

        client.request(
            "PATCH",
            f"/v1/appScreenshots/{shot_id}",
            body={
                "data": {
                    "type": "appScreenshots",
                    "id": shot_id,
                    "attributes": {
                        "uploaded": True,
                        "sourceFileChecksum": md5_hex,
                    },
                }
            },
        )

        # Poll Apple's asynchronous image verification until COMPLETE (or FAILED)
        deadline = time.monotonic() + 180.0
        while time.monotonic() < deadline:
            status_resp = client.request("GET", f"/v1/appScreenshots/{shot_id}")
            delivery = status_resp["data"]["attributes"].get("assetDeliveryState", {})
            state = delivery.get("state", "")
            if state == "COMPLETE":
                return shot_id
            if state == "FAILED":
                errors = delivery.get("errors", [])
                raise RuntimeError(f"Apple rejected screenshot {png_path.name}: {errors}")
            time.sleep(2.0)

        raise TimeoutError(f"Timed out waiting for App Store Connect to process {png_path.name}")
    except Exception:
        # Clean up orphaned/failed reservation so it doesn't consume Apple's 10-screenshot set cap.
        try:
            client.request("DELETE", f"/v1/appScreenshots/{shot_id}")
        except Exception:
            pass
        raise


def resolve_local_folder_for_asc_locale(device_dir: Path, asc_locale: str) -> Optional[Path]:
    direct = device_dir / asc_locale
    if direct.is_dir():
        return direct
    # Regional fallback for App Store Connect regional variants sharing our 12 catalogs
    fallbacks = {
        "en-GB": ("en-GB", "en-US"),
        "en-US": ("en-GB", "en-US"),
        "en-AU": ("en-GB", "en-US"),
        "en-CA": ("en-GB", "en-US"),
        "es-MX": ("es-ES",),
        "fr-CA": ("fr-FR",),
        "pt-PT": ("pt-BR",),
    }
    for alt in fallbacks.get(asc_locale, ()):
        cand = device_dir / alt
        if cand.is_dir():
            return cand
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description="Upload localized iOS screenshots to App Store Connect.")
    parser.add_argument("--screenshots-dir", required=True, help="Root folder containing iphone/ and/or ipad/ locale subfolders")
    parser.add_argument("--bundle-id", default="digital.versyx.versyxdesk")
    parser.add_argument("--key-id", default=os.environ.get("APP_STORE_CONNECT_API_KEY_ID", ""))
    parser.add_argument("--issuer-id", default=os.environ.get("APP_STORE_CONNECT_ISSUER_ID", ""))
    parser.add_argument("--key-file", required=True, help="Path to AuthKey_<KEY_ID>.p8")
    parser.add_argument("--version", default="", help="Optional specific App Store version string (e.g. 0.3.0)")
    parser.add_argument("--dry-run", action="store_true", help="Inspect App Store Connect state without mutating screenshots")
    parser.add_argument("--summary-md", default="", help="Optional path to append a Markdown summary report")
    args = parser.parse_args()

    if not args.key_id or not args.issuer_id:
        sys.exit("Missing --key-id / --issuer-id (or APP_STORE_CONNECT_API_KEY_ID / APP_STORE_CONNECT_ISSUER_ID).")
    key_path = Path(args.key_file).resolve()
    if not key_path.is_file():
        sys.exit(f"App Store Connect API key file not found: {key_path}")

    shots_root = Path(args.screenshots_dir).resolve()
    if not shots_root.is_dir():
        sys.exit(f"Screenshots directory not found: {shots_root}")

    client = AscClient(args.key_id.strip(), args.issuer_id.strip(), key_path)

    # 1. Locate App by bundleId
    q_bundle = urllib.parse.quote(args.bundle_id)
    apps = client.get_all(f"/v1/apps?filter[bundleId]={q_bundle}")
    if not apps:
        sys.exit(f"App Store Connect app not found for bundleId '{args.bundle_id}'.")
    app_id = apps[0]["id"]
    app_name = apps[0].get("attributes", {}).get("name", args.bundle_id)
    print(f"[asc] App: {app_name} (id={app_id})", flush=True)

    # 2. Locate editable iOS App Store Version
    versions = client.get_all(f"/v1/apps/{app_id}/appStoreVersions?filter[platform]=IOS&limit=20")
    editable = [
        v for v in versions
        if v.get("attributes", {}).get("appStoreState") in EDITABLE_VERSION_STATES
    ]
    if args.version.strip():
        editable = [
            v for v in editable
            if v.get("attributes", {}).get("versionString") == args.version.strip()
        ]
    if not editable:
        states = [(v.get("attributes", {}).get("versionString"), v.get("attributes", {}).get("appStoreState")) for v in versions]
        sys.exit(f"No editable iOS App Store version found (requested='{args.version or 'auto'}'). Found: {states}")

    editable.sort(
        key=lambda v: EDITABLE_VERSION_STATE_PRIORITY.get(
            v.get("attributes", {}).get("appStoreState", ""), 99
        )
    )
    version = editable[0]
    version_id = version["id"]
    version_str = version["attributes"]["versionString"]
    version_state = version["attributes"]["appStoreState"]
    print(f"[asc] Target version: {version_str} ({version_state}, id={version_id})", flush=True)

    # 3. Fetch existing localizations on this version
    locs = client.get_all(f"/v1/appStoreVersions/{version_id}/appStoreVersionLocalizations?limit=50")
    loc_by_code = {loc["attributes"]["locale"]: loc["id"] for loc in locs}
    print(f"[asc] Existing App Store Connect localizations ({len(loc_by_code)}): {', '.join(sorted(loc_by_code))}", flush=True)

    uploaded_rows: List[str] = []
    skipped_unconfigured: List[str] = []

    for device_class in ("iphone", "ipad"):
        dev_dir = shots_root / device_class
        if not dev_dir.is_dir():
            continue

        local_locales = sorted(p.name for p in dev_dir.iterdir() if p.is_dir())
        for loc_name in local_locales:
            matched_en = loc_name in ("en-GB", "en-US") and any(e in loc_by_code for e in ("en-GB", "en-US"))
            if loc_name not in loc_by_code and not matched_en:
                skipped_unconfigured.append(f"{device_class}/{loc_name}")

        for asc_locale, loc_id in sorted(loc_by_code.items()):
            folder = resolve_local_folder_for_asc_locale(dev_dir, asc_locale)
            if folder is None:
                continue
            pngs = sorted(p for p in folder.iterdir() if p.suffix.lower() == ".png")
            if not pngs:
                continue
            validate_appstore_pngs(pngs, f"{device_class}/{asc_locale}")

            set_id, display_type = find_or_create_screenshot_set(client, loc_id, device_class, args.dry_run)
            if args.dry_run:
                print(
                    f"[asc][dry-run] Would replace {device_class}/{asc_locale} ({display_type}) "
                    f"with {len(pngs)} PNGs from {folder.name}",
                    flush=True,
                )
                uploaded_rows.append(f"| `{device_class}` | `{asc_locale}` | `{display_type}` | {len(pngs)} (dry-run) |")
                continue

            assert set_id is not None
            existing_shots = client.get_all(f"/v1/appScreenshotSets/{set_id}/appScreenshots?limit=50")
            for old in existing_shots:
                client.request("DELETE", f"/v1/appScreenshots/{old['id']}")

            new_ids: List[str] = []
            for png in pngs:
                print(f"[asc] Uploading {device_class}/{asc_locale}/{png.name} -> {display_type} ...", flush=True)
                new_ids.append(upload_one_screenshot(client, set_id, png))

            # Enforce exact 01..08 ordering
            client.request(
                "PATCH",
                f"/v1/appScreenshotSets/{set_id}/relationships/appScreenshots",
                body={"data": [{"type": "appScreenshots", "id": sid} for sid in new_ids]},
            )
            uploaded_rows.append(f"| `{device_class}` | `{asc_locale}` | `{display_type}` | {len(new_ids)} uploaded |")
            print(f"[asc] Completed {device_class}/{asc_locale} ({len(new_ids)} screenshots).", flush=True)

    if skipped_unconfigured:
        print(
            "[asc] Note: Generated locales not yet added to this App Store Connect version "
            "(add those languages in App Store Connect first if you want screenshots uploaded for them): "
            + ", ".join(skipped_unconfigured),
            flush=True,
        )

    if args.summary_md:
        lines = [
            f"## App Store Connect Screenshot Upload ({version_str} · `{version_state}`)",
            "",
            "| Device | Locale | Display Type | Result |",
            "| --- | --- | --- | --- |",
        ]
        if uploaded_rows:
            lines.extend(uploaded_rows)
        else:
            lines.append("| — | — | — | No matching App Store Connect localizations updated |")
        if skipped_unconfigured:
            lines.extend([
                "",
                "> Locales generated in the artifact ZIP but not yet added to this App Store Connect version: "
                + ", ".join(f"`{x}`" for x in skipped_unconfigured),
            ])
        lines.append("")
        with open(args.summary_md, "a", encoding="utf-8") as f:
            f.write("\n".join(lines))

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
