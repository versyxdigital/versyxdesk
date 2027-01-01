#!/usr/bin/env python3
"""
Composites raw iOS Simulator screenshots into calm Versyx Digital monochrome App Store
marketing cards with localized headlines & subtitles across all 12 supported locales,
and generates a self-contained `preview.html` gallery for instant local review.

Works on macOS (GitHub Actions `xcode-27`), Linux, and Windows (requires Pillow).

Usage:
  python3 scripts/frame-appstore-screenshots.py \
      --raw-dir dist-screenshots/raw \
      --framed-dir dist-screenshots/framed \
      --preview-html dist-screenshots/preview.html
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

try:
    from PIL import Image, ImageDraw, ImageFilter, ImageFont
except ImportError as exc:
    sys.exit(f"Pillow is required (`python3 -m pip install Pillow`): {exc}")


REPO_ROOT = Path(__file__).resolve().parent.parent
BUNDLED_FONTS_DIR = REPO_ROOT / "mobile" / "ios" / "App" / "Resources" / "Fonts"

# Exact App Store Connect accepted portrait dimensions.
TARGET_DIMENSIONS: Dict[str, Tuple[int, int]] = {
    "iphone": (1320, 2868),  # 6.9" iPhone (APP_IPHONE_67 slot)
    "ipad": (2064, 2752),    # 13" iPad Pro (APP_IPAD_PRO_3GEN_129 slot)
}

ACCEPTED_DIMENSIONS: Dict[str, set] = {
    # Strict 6.9"/6.7" APP_IPHONE_67 dimensions (excluding 6.5" sizes which belong to APP_IPHONE_65)
    "iphone": {(1320, 2868), (1290, 2796)},
    "ipad": {(2064, 2752), (2048, 2732)},
}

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

# Localized App Store marketing copy (headline, subtitle) per screen across all 12 locales.
# Keyed by canonical VersyxDesk locale tag (`en`, `fr`, `de`, `es`, `it`, `pl`, `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko`).
MARKETING_COPY: Dict[str, Dict[str, Tuple[str, str]]] = {
    "en": {
        "01_live_desktop": ("60 FPS Windows Desktop", "Hardware HEVC streaming over encrypted QUIC"),
        "02_mission_control": ("All Your PCs in One Place", "Live status, quick connect, and Wake-on-LAN"),
        "03_copilot_live": ("AI Co-Pilot with Approvals", "Review every action before it runs on your PC"),
        "04_copilot_thread": ("Chat with Your Workstation", "Track agent steps and formatted answers anywhere"),
        "05_session_controls": ("Native Touch & Controls", "Trackpad, gaming keymaps, monitors, and shell"),
        "06_add_pc_pairing": ("Pair in Seconds with QR", "Pinned TLS 1.3 security with zero port forwarding"),
        "07_file_transfers": ("Verified File Transfers", "Stream files up to 2 GB with integrity checks"),
        "08_security_vault": ("Protected by Face ID", "Credentials stay strictly on your device"),
    },
    "fr": {
        "01_live_desktop": ("Bureau Windows à 60 i/s", "Diffusion HEVC matérielle sur QUIC chiffré"),
        "02_mission_control": ("Tous vos PC réunis", "État en direct, accès rapide et Wake-on-LAN"),
        "03_copilot_live": ("Co-Pilote IA sous contrôle", "Validez chaque action avant son exécution"),
        "04_copilot_thread": ("Dialoguez avec votre PC", "Suivez les agents et leurs réponses partout"),
        "05_session_controls": ("Contrôles iOS natifs", "Trackpad, profils jeu, écrans et terminal"),
        "06_add_pc_pairing": ("Associez par QR en 2 s", "Sécurité TLS 1.3 épinglée sans réglage réseau"),
        "07_file_transfers": ("Transferts vérifiés", "Envoyez des fichiers jusqu’à 2 Go en sécurité"),
        "08_security_vault": ("Protégé par Face ID", "Vos identifiants restent sur votre appareil"),
    },
    "de": {
        "01_live_desktop": ("Windows-Desktop mit 60 FPS", "Hardware-HEVC-Streaming über verschlüsseltes QUIC"),
        "02_mission_control": ("Alle PCs an einem Ort", "Live-Status, Schnellzugriff und Wake-on-LAN"),
        "03_copilot_live": ("KI-Copilot mit Freigabe", "Prüfe jede Aktion, bevor sie auf dem PC läuft"),
        "04_copilot_thread": ("Chat mit deiner Workstation", "Verfolge Agenten-Schritte und Berichte mobil"),
        "05_session_controls": ("Native iOS-Steuerung", "Trackpad, Gaming-Layouts, Monitore & Shell"),
        "06_add_pc_pairing": ("In Sekunden per QR koppeln", "Gepinntes TLS 1.3 ohne Portweiterleitung"),
        "07_file_transfers": ("Geprüfte Dateiübertragung", "Dateien bis 2 GB sicher mit Prüfsummen senden"),
        "08_security_vault": ("Geschützt mit Face ID", "Zugangsdaten bleiben lokal auf deinem Gerät"),
    },
    "es": {
        "01_live_desktop": ("Escritorio Windows a 60 FPS", "Streaming HEVC por hardware sobre QUIC cifrado"),
        "02_mission_control": ("Todos tus PC en un lugar", "Estado en vivo, acceso rápido y Wake-on-LAN"),
        "03_copilot_live": ("Copiloto IA con aprobación", "Revisa cada acción antes de ejecutarla en tu PC"),
        "04_copilot_thread": ("Chatea con tu estación", "Sigue los pasos y resultados desde tu iPhone"),
        "05_session_controls": ("Control táctil nativo", "Trackpad, controles gaming, monitores y consola"),
        "06_add_pc_pairing": ("Vincula por QR al instante", "Seguridad TLS 1.3 fijada sin abrir puertos"),
        "07_file_transfers": ("Transferencias verificadas", "Envía archivos de hasta 2 GB con verificación"),
        "08_security_vault": ("Protegido con Face ID", "Tus credenciales se quedan solo en tu dispositivo"),
    },
    "it": {
        "01_live_desktop": ("Desktop Windows a 60 FPS", "Streaming HEVC hardware su QUIC cifrato"),
        "02_mission_control": ("Tutti i tuoi PC in un posto", "Stato live, connessione rapida e Wake-on-LAN"),
        "03_copilot_live": ("Co-Pilota IA con conferma", "Approva ogni azione prima che venga eseguita"),
        "04_copilot_thread": ("Chatta con la workstation", "Segui i passaggi e i report ovunque ti trovi"),
        "05_session_controls": ("Controlli iOS nativi", "Trackpad, profili gaming, monitor e shell"),
        "06_add_pc_pairing": ("Abbina con QR in un attimo", "TLS 1.3 verificato senza aprire porte"),
        "07_file_transfers": ("Trasferimenti verificati", "Invia file fino a 2 GB con controllo integrità"),
        "08_security_vault": ("Protetto con Face ID", "Le credenziali restano solo sul dispositivo"),
    },
    "pl": {
        "01_live_desktop": ("Pulpit Windows w 60 kl./s", "Sprzętowy HEVC przez szyfrowany QUIC"),
        "02_mission_control": ("Wszystkie PC w jednym miejscu", "Status na żywo, szybki dostęp i Wake-on-LAN"),
        "03_copilot_live": ("Asystent AI pod kontrolą", "Zatwierdzaj każdą akcję przed uruchomieniem"),
        "04_copilot_thread": ("Czat ze stacją roboczą", "Śledź kroki agenta i wyniki w dowolnym miejscu"),
        "05_session_controls": ("Natywne sterowanie iOS", "Gładzik, układ do gier, monitory i terminal"),
        "06_add_pc_pairing": ("Parowanie QR w sekundę", "TLS 1.3 bez przekierowywania portów"),
        "07_file_transfers": ("Zweryfikowany transfer", "Przesyłaj pliki do 2 GB z kontrolą sumy"),
        "08_security_vault": ("Ochrona przez Face ID", "Dane logowania zostają tylko na urządzeniu"),
    },
    "pt-BR": {
        "01_live_desktop": ("Desktop Windows em 60 FPS", "Streaming HEVC por hardware com QUIC cifrado"),
        "02_mission_control": ("Todos os PCs em um só lugar", "Status ao vivo, acesso rápido e Wake-on-LAN"),
        "03_copilot_live": ("Co-Piloto IA com aprovação", "Revise cada ação antes de rodar no seu PC"),
        "04_copilot_thread": ("Converse com sua estação", "Acompanhe passos e relatórios de onde estiver"),
        "05_session_controls": ("Controles nativos no iOS", "Trackpad, controles para jogos, telas e shell"),
        "06_add_pc_pairing": ("Pareie por QR em segundos", "TLS 1.3 fixado sem abrir portas no roteador"),
        "07_file_transfers": ("Transferências verificadas", "Envie arquivos de até 2 GB com verificação"),
        "08_security_vault": ("Protegido com Face ID", "Suas credenciais ficam só no seu dispositivo"),
    },
    "ru": {
        "01_live_desktop": ("Windows в 60 кадров/с", "Аппаратный HEVC поверх шифрованного QUIC"),
        "02_mission_control": ("Все ПК в одном списке", "Статус онлайн, быстрый вход и Wake-on-LAN"),
        "03_copilot_live": ("ИИ-помощник с проверкой", "Подтверждайте каждое действие перед запуском"),
        "04_copilot_thread": ("Чат с рабочей станцией", "Следите за шагами агента и отчётами с телефона"),
        "05_session_controls": ("Удобное управление iOS", "Трекпад, игровая раскладка, экраны и терминал"),
        "06_add_pc_pairing": ("Подключение по QR-коду", "Защита TLS 1.3 без проброса портов"),
        "07_file_transfers": ("Проверенная передача", "Отправка файлов до 2 ГБ с проверкой хэша"),
        "08_security_vault": ("Защита через Face ID", "Ключи и пароли хранятся только на устройстве"),
    },
    "uk": {
        "01_live_desktop": ("Windows у 60 кадр/с", "Апаратний HEVC через шифрований QUIC"),
        "02_mission_control": ("Усі ПК в одному місці", "Статус наживо, швидкий вхід і Wake-on-LAN"),
        "03_copilot_live": ("ШІ-помічник під контролем", "Підтверджуйте кожну дію перед виконанням"),
        "04_copilot_thread": ("Чат із робочою станцією", "Стежте за кроками агента й звітами з iPhone"),
        "05_session_controls": ("Нативне керування iOS", "Трекпад, ігровий профіль, монітори й shell"),
        "06_add_pc_pairing": ("Підключення за QR-кодом", "Перевірений TLS 1.3 без прокидання портів"),
        "07_file_transfers": ("Перевірена передача файлів", "Надсилайте файли до 2 ГБ із перевіркою"),
        "08_security_vault": ("Захист через Face ID", "Облікові дані лишаються лише на пристрої"),
    },
    "ja": {
        "01_live_desktop": ("60 FPS Windowsデスクトップ", "暗号化QUICによるハードウェアHEVC配信"),
        "02_mission_control": ("すべてのPCを一元管理", "オンライン状態の確認、接続、Wake-on-LAN"),
        "03_copilot_live": ("承認付きAIコパイロット", "実行前に操作内容をプレビューして承認"),
        "04_copilot_thread": ("外出先からAIと対話", "エージェントの進捗と結果をリアルタイム確認"),
        "05_session_controls": ("iOSに馴染む操作性", "トラックパッド、ゲーム操作、画面切替、シェル"),
        "06_add_pc_pairing": ("QRコードで即ペアリング", "ポート開放不要・TLS 1.3ピン留め通信"),
        "07_file_transfers": ("検証済みファイル転送", "最大2 GBのファイルを安全に送受信"),
        "08_security_vault": ("Face IDでしっかり保護", "認証情報は端末内キーチェーンに厳重保存"),
    },
    "zh-CN": {
        "01_live_desktop": ("60 FPS 流畅 Windows 桌面", "基于加密 QUIC 的硬件 HEVC 低延迟串流"),
        "02_mission_control": ("集中管理所有电脑", "实时在线状态、一键连接与网络唤醒"),
        "03_copilot_live": ("可控的 AI 副驾驶", "每项桌面操作执行前均可预览并审批"),
        "04_copilot_thread": ("随时与工作站对话", "在手机上查看智能体步骤与清晰报告"),
        "05_session_controls": ("原生 iOS 触控与工具", "触控板、游戏键位、多显示器与远程终端"),
        "06_add_pc_pairing": ("扫码即刻安全配对", "固定 TLS 1.3 证书校验，无需端口转发"),
        "07_file_transfers": ("完整校验的文件传输", "支持高达 2 GB 文件分块传输与校验"),
        "08_security_vault": ("Face ID 安全保护", "令牌与密码仅保存在本机钥匙串中"),
    },
    "ko": {
        "01_live_desktop": ("60 FPS Windows 데스크톱", "암호화된 QUIC 기반 하드웨어 HEVC 스트리밍"),
        "02_mission_control": ("모든 PC를 한곳에서", "실시간 상태, 빠른 연결 및 Wake-on-LAN"),
        "03_copilot_live": ("승인 기반 AI 코파일럿", "PC에서 실행 전 모든 작업을 미리 확인"),
        "04_copilot_thread": ("어디서나 워크스테이션과 대화", "에이전트 단계와 결과를 한눈에 확인"),
        "05_session_controls": ("네이티브 iOS 제어", "트랙패드, 게임 키맵, 모니터 및 원격 셸"),
        "06_add_pc_pairing": ("QR 코드로 간편 연결", "포트 포워딩 없이 고정 TLS 1.3 보안 연결"),
        "07_file_transfers": ("무결성 검증 파일 전송", "최대 2 GB 파일을 안전하게 전송"),
        "08_security_vault": ("Face ID 보안 잠금", "인증 정보는 기기 내에만 안전하게 보관"),
    },
}

ASC_TO_CANONICAL: Dict[str, str] = {
    "en-GB": "en",
    "en-US": "en",
    "en": "en",
    "fr-FR": "fr",
    "fr": "fr",
    "de-DE": "de",
    "de": "de",
    "es-ES": "es",
    "es": "es",
    "it": "it",
    "pl": "pl",
    "pt-BR": "pt-BR",
    "ru": "ru",
    "uk": "uk",
    "ja": "ja",
    "zh-Hans": "zh-CN",
    "zh-CN": "zh-CN",
    "ko": "ko",
}


def _find_macos_asset_fonts(filename: str) -> List[Path]:
    """Finds dynamic macOS 15+ MobileAsset font bundles (e.g. PingFang.ttc) under /System/Library/AssetsV2."""
    root = Path("/System/Library/AssetsV2")
    if not root.is_dir():
        return []
    found: List[Path] = []
    for asset_dir in sorted(root.glob("com_apple_MobileAsset_Font*")):
        for match in sorted(asset_dir.rglob(filename)):
            if match.is_file():
                found.append(match)
    return found


def _select_ttc_face(path: Path, size: int, preferred_substrings: List[str], preferred_styles: List[str]) -> Optional[ImageFont.FreeTypeFont]:
    """Inspects every face inside a `.ttc` font collection via `getname()` to choose the right script & weight."""
    best_score = -1
    best_font: Optional[ImageFont.FreeTypeFont] = None
    for idx in range(32):
        try:
            font = ImageFont.truetype(str(path), size=size, index=idx)
        except OSError:
            break
        family, style = font.getname()
        full = f"{family} {style}".lower()
        score = 0
        for rank, token in enumerate(preferred_substrings):
            if token.lower() in full:
                score += 100 - rank * 10
                break
        for rank, st in enumerate(preferred_styles):
            if st.lower() in style.lower():
                score += 40 - rank * 8
                break
        if score > best_score:
            best_score = score
            best_font = font
    return best_font


def load_font(canonical_locale: str, size: int, bold: bool) -> ImageFont.FreeTypeFont:
    weight_styles = ["semibold", "demibold", "bold", "medium", "w6"] if bold else ["regular", "normal", "w3", "light", "medium"]

    if canonical_locale == "ja":
        ttc_specs: List[Tuple[Path, List[str]]] = [
            (Path("/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc" if bold else "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"), ["hiragino", "sans"]),
            (Path("/System/Library/Fonts/Hiragino Sans GB.ttc"), ["hiragino"]),
        ]
        for p in _find_macos_asset_fonts("HiraginoSans*.ttc") + _find_macos_asset_fonts("PingFang.ttc"):
            ttc_specs.append((p, ["hiragino", "pingfang"]))
        ttc_specs.extend([
            (Path(r"C:\Windows\Fonts\YuGothB.ttc" if bold else r"C:\Windows\Fonts\YuGothM.ttc"), ["yu gothic", "yugothic"]),
            (Path(r"C:\Windows\Fonts\meiryob.ttc" if bold else r"C:\Windows\Fonts\meiryo.ttc"), ["meiryo"]),
            (Path("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"), ["arial"]),
        ])
        for path, subs in ttc_specs:
            if path.is_file():
                font = _select_ttc_face(path, size, subs, weight_styles)
                if font is not None:
                    return font
        raise RuntimeError(f"No suitable Japanese TrueType/OpenType font found for size={size} bold={bold}")

    if canonical_locale == "zh-CN":
        ttc_specs = []
        for p in [Path("/System/Library/Fonts/PingFang.ttc")] + _find_macos_asset_fonts("PingFang.ttc"):
            ttc_specs.append((p, ["pingfang sc", "pingfangsc", "pingfang"]))
        ttc_specs.extend([
            (Path("/System/Library/Fonts/STHeiti Medium.ttc" if bold else "/System/Library/Fonts/STHeiti Light.ttc"), ["heiti sc", "stheiti", "heiti"]),
            (Path("/System/Library/Fonts/Hiragino Sans GB.ttc"), ["hiragino sans gb", "hiragino"]),
            (Path(r"C:\Windows\Fonts\msyhbd.ttc" if bold else r"C:\Windows\Fonts\msyh.ttc"), ["yahei", "microsoft"]),
            (Path("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"), ["arial"]),
        ])
        for path, subs in ttc_specs:
            if path.is_file():
                font = _select_ttc_face(path, size, subs, weight_styles)
                if font is not None:
                    return font
        raise RuntimeError(f"No suitable Simplified Chinese TrueType/OpenType font found for size={size} bold={bold}")

    if canonical_locale == "ko":
        ttc_specs = [
            (Path("/System/Library/Fonts/AppleSDGothicNeo.ttc"), ["apple sd gothic neo", "gothic"]),
            (Path("/System/Library/Fonts/Supplemental/AppleGothic.ttf"), ["applegothic", "gothic"]),
            (Path(r"C:\Windows\Fonts\malgunbd.ttf" if bold else r"C:\Windows\Fonts\malgun.ttf"), ["malgun"]),
            (Path("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"), ["arial"]),
        ]
        for p in _find_macos_asset_fonts("AppleSDGothicNeo.ttc"):
            ttc_specs.insert(1, (p, ["apple sd gothic neo", "gothic"]))
        for path, subs in ttc_specs:
            if path.is_file():
                font = _select_ttc_face(path, size, subs, weight_styles)
                if font is not None:
                    return font
        raise RuntimeError(f"No suitable Korean TrueType/OpenType font found for size={size} bold={bold}")

    # Latin & Cyrillic (`en`, `fr`, `de`, `es`, `it`, `pl`, `pt-BR`, `ru`, `uk`):
    # Bundled Geist has 100% glyph coverage for Latin Extended and Cyrillic (ru/uk).
    direct_candidates: List[Path] = [
        BUNDLED_FONTS_DIR / ("Geist-SemiBold.ttf" if bold else "Geist-Regular.ttf"),
        Path("/System/Library/Fonts/HelveticaNeue.ttc"),
        Path("/System/Library/Fonts/SFNS.ttf"),
        Path(r"C:\Windows\Fonts\segoeuib.ttf" if bold else r"C:\Windows\Fonts\segoeui.ttf"),
        Path("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf" if bold else "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ]
    for path in direct_candidates:
        if path.is_file():
            if path.suffix.lower() == ".ttc":
                font = _select_ttc_face(path, size, ["helvetica", "sf"], weight_styles)
                if font is not None:
                    return font
            else:
                try:
                    return ImageFont.truetype(str(path), size=size)
                except OSError:
                    continue

    raise RuntimeError(f"No suitable TrueType/OpenType font found for locale '{canonical_locale}' (size={size}, bold={bold})")


def wrap_text_unbounded(draw: ImageDraw.ImageDraw, text: str, font: ImageFont.FreeTypeFont, max_width: int, is_cjk: bool) -> List[str]:
    if draw.textlength(text, font=font) <= max_width:
        return [text]

    if is_cjk:
        lines: List[str] = []
        current = ""
        for ch in text:
            candidate = current + ch
            if draw.textlength(candidate, font=font) <= max_width or not current:
                current = candidate
            else:
                lines.append(current)
                current = ch
        if current:
            lines.append(current)
        return lines

    words = text.split()
    lines = []
    current = ""
    for word in words:
        candidate = word if not current else f"{current} {word}"
        if draw.textlength(candidate, font=font) <= max_width or not current:
            current = candidate
        else:
            lines.append(current)
            current = word
    if current:
        lines.append(current)
    return lines


def fit_text_lines(
    draw: ImageDraw.ImageDraw,
    text: str,
    canonical_locale: str,
    initial_size: int,
    min_size: int,
    bold: bool,
    max_width: int,
    max_lines: int,
    is_cjk: bool,
) -> Tuple[ImageFont.FreeTypeFont, int, List[str]]:
    """Steps font size down smoothly until text wraps cleanly within `max_lines` without ever truncating words."""
    size = initial_size
    while size >= min_size:
        font = load_font(canonical_locale, size, bold=bold)
        lines = wrap_text_unbounded(draw, text, font, max_width, is_cjk)
        if len(lines) <= max_lines and all(draw.textlength(line, font=font) <= max_width for line in lines):
            return font, size, lines
        size = max(min_size - 1, int(size * 0.92))
    font = load_font(canonical_locale, min_size, bold=bold)
    return font, min_size, wrap_text_unbounded(draw, text, font, max_width, is_cjk)


def make_editorial_backdrop(width: int, height: int) -> Image.Image:
    # Calm Versyx Digital monochrome stage (#060606) with a subtle top ambient gradient
    base = Image.new("RGB", (width, height), (6, 6, 6))
    glow = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    draw = ImageDraw.Draw(glow)
    cx = width // 2
    cy = int(height * 0.10)
    max_r = int(width * 0.85)
    for step in range(28, 0, -1):
        frac = step / 28.0
        r = int(max_r * frac)
        alpha = int(20 * ((1.0 - frac) ** 1.5))
        if alpha > 0:
            draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill=(42, 48, 62, alpha))
    return Image.alpha_composite(base.convert("RGBA"), glow).convert("RGB")


def round_image_corners(img: Image.Image, radius: int) -> Image.Image:
    mask = Image.new("L", img.size, 0)
    draw = ImageDraw.Draw(mask)
    draw.rounded_rectangle((0, 0, img.size[0], img.size[1]), radius=radius, fill=255)
    out = Image.new("RGBA", img.size, (0, 0, 0, 0))
    out.paste(img.convert("RGBA"), (0, 0), mask)
    return out


def frame_screenshot(
    raw_path: Path,
    out_path: Path,
    device_class: str,
    asc_locale: str,
    screen_id: str,
) -> Tuple[int, int]:
    canonical = ASC_TO_CANONICAL.get(asc_locale, "en")
    copy_table = MARKETING_COPY.get(canonical, MARKETING_COPY["en"])
    headline, subtitle = copy_table.get(screen_id, MARKETING_COPY["en"][screen_id])
    is_cjk = canonical in ("ja", "zh-CN", "ko")

    with Image.open(raw_path) as im:
        raw_img = im.convert("RGB")
    raw_w, raw_h = raw_img.size

    if (raw_w, raw_h) in ACCEPTED_DIMENSIONS.get(device_class, set()):
        canvas_w, canvas_h = raw_w, raw_h
    else:
        canvas_w, canvas_h = TARGET_DIMENSIONS[device_class]

    canvas = make_editorial_backdrop(canvas_w, canvas_h).convert("RGBA")
    draw = ImageDraw.Draw(canvas)

    # Typography sizing proportional to canvas width (auto-shrinks instead of truncating)
    pad_x = int(canvas_w * 0.075)
    max_text_w = canvas_w - pad_x * 2
    headline_size = int(canvas_w * (0.058 if device_class == "iphone" else 0.044))
    subtitle_size = int(canvas_w * (0.033 if device_class == "iphone" else 0.025))
    if is_cjk:
        headline_size = int(headline_size * 0.90)
        subtitle_size = int(subtitle_size * 0.92)

    h_font, headline_size, h_lines = fit_text_lines(
        draw,
        headline,
        canonical_locale=canonical,
        initial_size=headline_size,
        min_size=max(24, int(headline_size * 0.65)),
        bold=True,
        max_width=max_text_w,
        max_lines=2,
        is_cjk=is_cjk,
    )
    s_font, subtitle_size, s_lines = fit_text_lines(
        draw,
        subtitle,
        canonical_locale=canonical,
        initial_size=subtitle_size,
        min_size=max(18, int(subtitle_size * 0.68)),
        bold=False,
        max_width=max_text_w,
        max_lines=2,
        is_cjk=is_cjk,
    )

    top_y = int(canvas_h * (0.048 if device_class == "iphone" else 0.042))
    h_line_step = int(headline_size * 1.24)
    s_line_step = int(subtitle_size * 1.32)

    y = top_y
    for line in h_lines:
        tw = draw.textlength(line, font=h_font)
        draw.text(((canvas_w - tw) * 0.5, y), line, font=h_font, fill=(245, 245, 247, 255))
        y += h_line_step

    y += int(canvas_h * 0.008)
    for line in s_lines:
        tw = draw.textlength(line, font=s_font)
        draw.text(((canvas_w - tw) * 0.5, y), line, font=s_font, fill=(154, 154, 163, 255))
        y += s_line_step

    # Device frame placement below caption block (never clipping bottom TabBar/KeyboardBar)
    frame_top = y + int(canvas_h * 0.030)
    frame_bottom_margin = int(canvas_h * 0.032)
    avail_h = max(400, canvas_h - frame_top - frame_bottom_margin)
    avail_w = int(canvas_w * (0.855 if device_class == "iphone" else 0.84))

    bezel = max(12, int(canvas_w * 0.011))
    scale = min((avail_w - bezel * 2) / raw_w, (avail_h - bezel * 2) / raw_h)
    inner_w = max(1, int(round(raw_w * scale)))
    inner_h = max(1, int(round(raw_h * scale)))
    outer_w = inner_w + bezel * 2
    outer_h = inner_h + bezel * 2

    outer_x = (canvas_w - outer_w) // 2
    outer_y = frame_top + max(0, (avail_h - outer_h) // 2)

    inner_radius = int(round(inner_w * (0.115 if device_class == "iphone" else 0.036)))
    outer_radius = inner_radius + bezel

    # Ambient drop shadow behind device frame
    shadow_layer = Image.new("RGBA", (canvas_w, canvas_h), (0, 0, 0, 0))
    s_draw = ImageDraw.Draw(shadow_layer)
    shadow_offset_y = int(canvas_h * 0.012)
    s_draw.rounded_rectangle(
        (outer_x, outer_y + shadow_offset_y, outer_x + outer_w, outer_y + outer_h + shadow_offset_y),
        radius=outer_radius,
        fill=(0, 0, 0, 175),
    )
    shadow_layer = shadow_layer.filter(ImageFilter.GaussianBlur(radius=max(18, int(canvas_w * 0.022))))
    canvas = Image.alpha_composite(canvas, shadow_layer)

    # Subtle monochrome titanium outer shell + hairline highlight
    frame_layer = Image.new("RGBA", (canvas_w, canvas_h), (0, 0, 0, 0))
    f_draw = ImageDraw.Draw(frame_layer)
    f_draw.rounded_rectangle(
        (outer_x, outer_y, outer_x + outer_w, outer_y + outer_h),
        radius=outer_radius,
        fill=(14, 14, 16, 255),
        outline=(62, 62, 68, 255),
        width=max(2, int(canvas_w * 0.0025)),
    )
    canvas = Image.alpha_composite(canvas, frame_layer)

    resized = raw_img.resize((inner_w, inner_h), Image.Resampling.LANCZOS)
    rounded_screen = round_image_corners(resized, inner_radius)
    canvas.paste(rounded_screen, (outer_x + bezel, outer_y + bezel), rounded_screen)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    # App Store Connect requires RGB PNGs with NO alpha channel!
    canvas.convert("RGB").save(out_path, format="PNG", compress_level=4)
    return canvas_w, canvas_h


def build_preview_html(preview_path: Path, raw_dir: Path, framed_dir: Path, summary: dict) -> None:
    devices = summary.get("devices", {})
    payload_json = json.dumps(devices, ensure_ascii=False)
    rel_raw = os.path.relpath(raw_dir, preview_path.parent).replace("\\", "/")
    rel_framed = os.path.relpath(framed_dir, preview_path.parent).replace("\\", "/")

    doc = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>VersyxDesk iOS App Store Screenshots Preview</title>
<style>
  :root {{ color-scheme: dark; }}
  body {{ margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif; background: #060606; color: #f5f5f7; }}
  header {{ position: sticky; top: 0; z-index: 10; background: rgba(12,12,14,0.92); backdrop-filter: blur(12px); border-bottom: 1px solid #222; padding: 14px 20px; display: flex; flex-wrap: wrap; gap: 12px; align-items: center; }}
  h1 {{ margin: 0; font-size: 16px; font-weight: 600; margin-right: auto; }}
  select, button {{ background: #1c1c1e; color: #f5f5f7; border: 1px solid #333; border-radius: 8px; padding: 7px 12px; font-size: 13px; cursor: pointer; }}
  button.active {{ background: #22c55e; color: #041309; border-color: #22c55e; font-weight: 600; }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(260px, 1fr)); gap: 18px; padding: 20px; max-width: 1600px; margin: 0 auto; }}
  .card {{ background: #111114; border: 1px solid #222; border-radius: 14px; overflow: hidden; display: flex; flex-direction: column; }}
  .card img {{ width: 100%; height: auto; display: block; background: #000; }}
  .meta {{ padding: 10px 12px; font-size: 12px; color: #a1a1aa; display: flex; justify-content: space-between; }}
</style>
</head>
<body>
<header>
  <h1>VersyxDesk iOS App Store Screenshots</h1>
  <select id="deviceSel"></select>
  <select id="localeSel"></select>
  <button id="btnFramed" class="active">Framed</button>
  <button id="btnRaw">Raw</button>
</header>
<main class="grid" id="grid"></main>
<script>
const DATA = {payload_json};
const RAW_BASE = {json.dumps(rel_raw)};
const FRAMED_BASE = {json.dumps(rel_framed)};
let mode = "framed";

const devSel = document.getElementById("deviceSel");
const locSel = document.getElementById("localeSel");
const grid = document.getElementById("grid");
const btnFramed = document.getElementById("btnFramed");
const btnRaw = document.getElementById("btnRaw");

Object.keys(DATA).forEach(d => {{
  const opt = document.createElement("option");
  opt.value = d; opt.textContent = d.toUpperCase() + " (" + DATA[d].width + "×" + DATA[d].height + ")";
  devSel.appendChild(opt);
}});

function populateLocales() {{
  const dev = DATA[devSel.value];
  const prev = locSel.value;
  locSel.innerHTML = "";
  Object.keys(dev.locales).forEach(l => {{
    const opt = document.createElement("option");
    opt.value = l; opt.textContent = l;
    locSel.appendChild(opt);
  }});
  if (prev && dev.locales[prev]) locSel.value = prev;
  render();
}}

function render() {{
  const devKey = devSel.value;
  const loc = locSel.value;
  const files = (DATA[devKey] && DATA[devKey].locales[loc]) || [];
  const base = mode === "framed" ? FRAMED_BASE : RAW_BASE;
  grid.innerHTML = files.map(f => `
    <div class="card">
      <a href="${{base}}/${{devKey}}/${{loc}}/${{f}}" target="_blank">
        <img src="${{base}}/${{devKey}}/${{loc}}/${{f}}" loading="lazy" alt="${{f}}" />
      </a>
      <div class="meta"><span>${{f}}</span><span>${{loc}}</span></div>
    </div>
  `).join("");
}}

devSel.addEventListener("change", populateLocales);
locSel.addEventListener("change", render);
btnFramed.addEventListener("click", () => {{ mode = "framed"; btnFramed.classList.add("active"); btnRaw.classList.remove("active"); render(); }});
btnRaw.addEventListener("click", () => {{ mode = "raw"; btnRaw.classList.add("active"); btnFramed.classList.remove("active"); render(); }});
populateLocales();
</script>
</body>
</html>
"""
    preview_path.parent.mkdir(parents=True, exist_ok=True)
    preview_path.write_text(doc, encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description="Frame VersyxDesk iOS screenshots with localized headlines.")
    parser.add_argument("--raw-dir", required=True, help="Directory produced by capture-ios-screenshots.py")
    parser.add_argument("--framed-dir", required=True, help="Output directory for framed App Store PNGs")
    parser.add_argument("--preview-html", help="Optional HTML contact sheet output path")
    args = parser.parse_args()

    raw_dir = Path(args.raw_dir).resolve()
    framed_dir = Path(args.framed_dir).resolve()
    framed_dir.mkdir(parents=True, exist_ok=True)

    summary: dict = {"devices": {}}

    for device_class in ("iphone", "ipad"):
        dev_raw = raw_dir / device_class
        if not dev_raw.is_dir():
            continue
        locales_map: Dict[str, List[str]] = {}
        out_dims = TARGET_DIMENSIONS[device_class]

        for loc_dir in sorted(p for p in dev_raw.iterdir() if p.is_dir()):
            asc_locale = loc_dir.name
            out_files: List[str] = []
            for screen_id in SCREENS:
                src = loc_dir / f"{screen_id}.png"
                if not src.is_file():
                    continue
                dst = framed_dir / device_class / asc_locale / f"{screen_id}.png"
                out_dims = frame_screenshot(src, dst, device_class, asc_locale, screen_id)
                out_files.append(dst.name)
            if out_files:
                locales_map[asc_locale] = out_files
                print(
                    f"[frame] {device_class}/{asc_locale}: framed {len(out_files)} screens ({out_dims[0]}x{out_dims[1]})",
                    flush=True,
                )

        if locales_map:
            summary["devices"][device_class] = {
                "width": out_dims[0],
                "height": out_dims[1],
                "locales": locales_map,
            }

    if not summary["devices"]:
        sys.exit(f"No raw screenshot directories found under '{raw_dir}'")

    (framed_dir / "manifest.json").write_text(json.dumps(summary, indent=2, ensure_ascii=False), encoding="utf-8")
    if args.preview_html:
        build_preview_html(Path(args.preview_html).resolve(), raw_dir, framed_dir, summary)
        print(f"[frame] Wrote gallery preview -> {args.preview_html}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
