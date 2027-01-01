#if DEBUG
import CoreGraphics
import Foundation
import SwiftUI
import UIKit
import VersyxDeskLogic

// MARK: - Launch Configuration & Handshake Models

enum ScreenshotScreenId: String, CaseIterable, Sendable {
    case liveDesktop = "01_live_desktop"
    case missionControl = "02_mission_control"
    case copilotLive = "03_copilot_live"
    case copilotThread = "04_copilot_thread"
    case sessionControls = "05_session_controls"
    case addPcPairing = "06_add_pc_pairing"
    case fileTransfers = "07_file_transfers"
    case securityVault = "08_security_vault"
}

struct ScreenshotShowcaseConfig: Sendable {
    let localeBcp47: String
    let initialScreen: ScreenshotScreenId

    static func fromProcessArguments(_ args: [String] = ProcessInfo.processInfo.arguments) -> ScreenshotShowcaseConfig? {
        guard args.contains("--versyx-screenshot-mode") else { return nil }
        var locale = "en"
        var screen: ScreenshotScreenId = .liveDesktop

        if let idx = args.firstIndex(of: "--versyx-screenshot-locale"), idx + 1 < args.count {
            let raw = args[idx + 1].trimmingCharacters(in: .whitespacesAndNewlines)
            if !raw.isEmpty { locale = raw }
        }
        if let idx = args.firstIndex(of: "--versyx-screenshot-screen"), idx + 1 < args.count {
            if let parsed = ScreenshotScreenId(rawValue: args[idx + 1]) {
                screen = parsed
            }
        }
        return ScreenshotShowcaseConfig(localeBcp47: locale, initialScreen: screen)
    }
}

private struct ScreenshotCommandPayload: Codable {
    let screen: String
    let seq: Int
}

private struct ScreenshotReadyPayload: Codable {
    let screen: String
    let locale: String
    let seq: Int
}

// MARK: - Localized Sanitized Demo Copy (All 12 Production Locales)

private struct ScreenshotDemoCopy: Sendable {
    let workstationDesc: String
    let buildServerDesc: String
    let homePcDesc: String
    let approvalLabel: String
    let approvalActionSummary: String
    let threadTitle: String
    let threadPrompt: String
    let threadReplyMarkdown: String
    let playbook1Name: String
    let playbook1Desc: String
    let playbook2Name: String
    let playbook2Desc: String

    static func forLocale(_ bcp47: String) -> ScreenshotDemoCopy {
        switch bcp47 {
        case "fr":
            return ScreenshotDemoCopy(
                workstationDesc: "Station Windows 11 principale",
                buildServerDesc: "Hôte CI et Docker",
                homePcDesc: "Prêt pour Wake-on-LAN",
                approvalLabel: "Lancer les tests",
                approvalActionSummary: "Clic sur Run Tests (880, 452)",
                threadTitle: "Vérifier l'état du système",
                threadPrompt: "Vérifie l'état du système et de Docker sur Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** fonctionne normalement et est prêt pour le déploiement.

                | Indicateur | État |
                | --- | --- |
                | Système | Windows 11 Pro 24H2 |
                | CPU / RAM | 24 % · 15,4 / 32 Go |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 conteneurs actifs |
                | Disponibilité | 6 jours, 14 heures |
                """,
                playbook1Name: "Diagnostic système",
                playbook1Desc: "Inspecter CPU, mémoire, disque et services",
                playbook2Name: "Compiler et tester",
                playbook2Desc: "Lancer la suite de tests et résumer"
            )
        case "de":
            return ScreenshotDemoCopy(
                workstationDesc: "Haupt-Workstation (Windows 11)",
                buildServerDesc: "CI- & Docker-Host",
                homePcDesc: "Bereit für Wake-on-LAN",
                approvalLabel: "Tests ausführen",
                approvalActionSummary: "Klick auf Run Tests (880, 452)",
                threadTitle: "Systemzustand prüfen",
                threadPrompt: "Prüfe Systemzustand und Docker-Status auf Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** läuft stabil und ist bereit für das Deployment.

                | Kennzahl | Status |
                | --- | --- |
                | System | Windows 11 Pro 24H2 |
                | CPU / RAM | 24 % · 15,4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 Container aktiv |
                | Laufzeit | 6 Tage, 14 Stunden |
                """,
                playbook1Name: "Systemdiagnose",
                playbook1Desc: "CPU, Arbeitsspeicher, Speicher & Dienste prüfen",
                playbook2Name: "Build & Tests starten",
                playbook2Desc: "Testsuite ausführen und Ergebnis zusammenfassen"
            )
        case "es":
            return ScreenshotDemoCopy(
                workstationDesc: "Estación principal Windows 11",
                buildServerDesc: "Servidor CI y Docker",
                homePcDesc: "Listo para Wake-on-LAN",
                approvalLabel: "Ejecutar pruebas",
                approvalActionSummary: "Clic en Run Tests (880, 452)",
                threadTitle: "Revisar estado del sistema",
                threadPrompt: "Revisa el estado del sistema y de Docker en Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** está estable y listo para el despliegue.

                | Métrica | Estado |
                | --- | --- |
                | Sistema | Windows 11 Pro 24H2 |
                | CPU / RAM | 24 % · 15,4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 contenedores activos |
                | Actividad | 6 días, 14 horas |
                """,
                playbook1Name: "Diagnóstico del sistema",
                playbook1Desc: "Revisar CPU, memoria, disco y servicios",
                playbook2Name: "Compilar y probar",
                playbook2Desc: "Ejecutar pruebas y resumir resultados"
            )
        case "it":
            return ScreenshotDemoCopy(
                workstationDesc: "Workstation Windows 11 principale",
                buildServerDesc: "Host CI e Docker",
                homePcDesc: "Pronto per Wake-on-LAN",
                approvalLabel: "Avvia i test",
                approvalActionSummary: "Clic su Run Tests (880, 452)",
                threadTitle: "Controlla stato sistema",
                threadPrompt: "Controlla lo stato del sistema e di Docker su Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** è stabile e pronto per il rilascio.

                | Parametro | Stato |
                | --- | --- |
                | Sistema | Windows 11 Pro 24H2 |
                | CPU / RAM | 24% · 15,4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 container attivi |
                | Attività | 6 giorni, 14 ore |
                """,
                playbook1Name: "Controllo sistema",
                playbook1Desc: "Verifica CPU, memoria, disco e servizi",
                playbook2Name: "Compila ed esegui test",
                playbook2Desc: "Esegui la suite di test e riassumi"
            )
        case "pl":
            return ScreenshotDemoCopy(
                workstationDesc: "Główna stacja Windows 11",
                buildServerDesc: "Host CI i Docker",
                homePcDesc: "Gotowy na Wake-on-LAN",
                approvalLabel: "Uruchom testy",
                approvalActionSummary: "Kliknięcie Run Tests (880, 452)",
                threadTitle: "Sprawdź stan systemu",
                threadPrompt: "Sprawdź stan systemu i kontenerów Docker na Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** działa stabilnie i jest gotowa do wdrożenia.

                | Parametr | Stan |
                | --- | --- |
                | System | Windows 11 Pro 24H2 |
                | CPU / RAM | 24% · 15,4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 aktywnych kontenerów |
                | Czas pracy | 6 dni, 14 godz. |
                """,
                playbook1Name: "Diagnostyka systemu",
                playbook1Desc: "Sprawdź CPU, pamięć, dysk i usługi",
                playbook2Name: "Zbuduj i przetestuj",
                playbook2Desc: "Uruchom testy i podsumuj wynik"
            )
        case "pt-BR":
            return ScreenshotDemoCopy(
                workstationDesc: "Estação Windows 11 principal",
                buildServerDesc: "Host de CI e Docker",
                homePcDesc: "Pronto para Wake-on-LAN",
                approvalLabel: "Executar testes",
                approvalActionSummary: "Clique em Run Tests (880, 452)",
                threadTitle: "Verificar saúde do sistema",
                threadPrompt: "Verifique a saúde do sistema e o status do Docker no Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** está saudável e pronto para publicação.

                | Métrica | Status |
                | --- | --- |
                | Sistema | Windows 11 Pro 24H2 |
                | CPU / RAM | 24% · 15,4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 contêineres ativos |
                | Tempo ativo | 6 dias, 14 horas |
                """,
                playbook1Name: "Diagnóstico do sistema",
                playbook1Desc: "Inspecionar CPU, memória, disco e serviços",
                playbook2Name: "Compilar e testar",
                playbook2Desc: "Executar testes e resumir resultados"
            )
        case "ru":
            return ScreenshotDemoCopy(
                workstationDesc: "Основная рабочая станция Windows 11",
                buildServerDesc: "Сервер CI и Docker",
                homePcDesc: "Готов к Wake-on-LAN",
                approvalLabel: "Запустить тесты",
                approvalActionSummary: "Клик по Run Tests (880, 452)",
                threadTitle: "Проверка состояния системы",
                threadPrompt: "Проверь состояние системы и статус Docker на Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** работает стабильно и готова к релизу.

                | Параметр | Статус |
                | --- | --- |
                | Система | Windows 11 Pro 24H2 |
                | CPU / ОЗУ | 24% · 15,4 / 32 ГБ |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 контейнеров активно |
                | Аптайм | 6 дн., 14 ч |
                """,
                playbook1Name: "Диагностика системы",
                playbook1Desc: "Проверить CPU, память, диск и службы",
                playbook2Name: "Сборка и тесты",
                playbook2Desc: "Запустить тесты и подготовить отчёт"
            )
        case "uk":
            return ScreenshotDemoCopy(
                workstationDesc: "Основна станція Windows 11",
                buildServerDesc: "Сервер CI та Docker",
                homePcDesc: "Готовий до Wake-on-LAN",
                approvalLabel: "Запустити тести",
                approvalActionSummary: "Клік по Run Tests (880, 452)",
                threadTitle: "Перевірка стану системи",
                threadPrompt: "Перевір стан системи та статус Docker на Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** працює стабільно й готова до релізу.

                | Показник | Стан |
                | --- | --- |
                | Система | Windows 11 Pro 24H2 |
                | CPU / ОЗП | 24% · 15,4 / 32 ГБ |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 активних контейнерів |
                | Аптайм | 6 дн., 14 год |
                """,
                playbook1Name: "Діагностика системи",
                playbook1Desc: "Перевірити CPU, пам'ять, диск і служби",
                playbook2Name: "Збірка та тести",
                playbook2Desc: "Запустити тести та підсумувати результат"
            )
        case "ja":
            return ScreenshotDemoCopy(
                workstationDesc: "メイン Windows 11 ワークステーション",
                buildServerDesc: "CI・Docker ホスト",
                homePcDesc: "Wake-on-LAN 対応",
                approvalLabel: "テストを実行",
                approvalActionSummary: "Run Tests をクリック (880, 452)",
                threadTitle: "システム状態を確認",
                threadPrompt: "Studio Workstation のシステム状態と Docker の稼働状況を確認して。",
                threadReplyMarkdown: """
                **Studio Workstation** は正常に稼働しており、デプロイ可能です。

                | 項目 | 状態 |
                | --- | --- |
                | OS | Windows 11 Pro 24H2 |
                | CPU / RAM | 24% · 15.4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 コンテナ稼働中 |
                | 稼働時間 | 6日 14時間 |
                """,
                playbook1Name: "システムヘルス確認",
                playbook1Desc: "CPU・メモリ・ディスク・サービスを確認",
                playbook2Name: "ビルド＆テスト実行",
                playbook2Desc: "テストを実行して結果を要約"
            )
        case "zh-CN":
            return ScreenshotDemoCopy(
                workstationDesc: "主力 Windows 11 工作站",
                buildServerDesc: "CI 与 Docker 主机",
                homePcDesc: "支持 Wake-on-LAN 唤醒",
                approvalLabel: "运行测试",
                approvalActionSummary: "点击 Run Tests (880, 452)",
                threadTitle: "检查系统健康状态",
                threadPrompt: "检查 Studio Workstation 的系统状态和 Docker 容器运行情况。",
                threadReplyMarkdown: """
                **Studio Workstation** 运行稳定，已准备好进行发布。

                | 指标 | 状态 |
                | --- | --- |
                | 系统 | Windows 11 Pro 24H2 |
                | CPU / 内存 | 24% · 15.4 / 32 GB |
                | GPU | RTX 4090 (HEVC 硬件) |
                | Docker | 12 个容器运行中 |
                | 运行时间 | 6 天 14 小时 |
                """,
                playbook1Name: "系统健康检查",
                playbook1Desc: "检查 CPU、内存、磁盘与服务状态",
                playbook2Name: "构建与测试",
                playbook2Desc: "运行测试套件并汇总结果"
            )
        case "ko":
            return ScreenshotDemoCopy(
                workstationDesc: "기본 Windows 11 워크스테이션",
                buildServerDesc: "CI 및 Docker 호스트",
                homePcDesc: "Wake-on-LAN 준비됨",
                approvalLabel: "테스트 실행",
                approvalActionSummary: "Run Tests 클릭 (880, 452)",
                threadTitle: "시스템 상태 확인",
                threadPrompt: "Studio Workstation의 시스템 상태와 Docker 컨테이너를 확인해 줘.",
                threadReplyMarkdown: """
                **Studio Workstation**이 정상 작동 중이며 배포 준비가 완료되었습니다.

                | 항목 | 상태 |
                | --- | --- |
                | OS | Windows 11 Pro 24H2 |
                | CPU / RAM | 24% · 15.4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 컨테이너 12개 실행 중 |
                | 가동 시간 | 6일 14시간 |
                """,
                playbook1Name: "시스템 상태 점검",
                playbook1Desc: "CPU, 메모리, 디스크 및 서비스 확인",
                playbook2Name: "빌드 및 테스트",
                playbook2Desc: "테스트를 실행하고 결과 요약"
            )
        default:
            return ScreenshotDemoCopy(
                workstationDesc: "Primary Windows 11 workstation",
                buildServerDesc: "CI & Docker host",
                homePcDesc: "Wake-on-LAN ready",
                approvalLabel: "Run Release Tests",
                approvalActionSummary: "Click Run Tests (880, 452)",
                threadTitle: "Check system health",
                threadPrompt: "Inspect system health and Docker status on Studio Workstation.",
                threadReplyMarkdown: """
                **Studio Workstation** is healthy and ready for deployment.

                | Metric | Status |
                | --- | --- |
                | OS | Windows 11 Pro 24H2 |
                | CPU / RAM | 24% · 15.4 / 32 GB |
                | GPU | RTX 4090 (HEVC HW) |
                | Docker | 12 containers running |
                | Uptime | 6 days, 14 hours |
                """,
                playbook1Name: "System Health Check",
                playbook1Desc: "Inspect CPU, memory, disk & services",
                playbook2Name: "Build & Test Workspace",
                playbook2Desc: "Run tests and summarize results"
            )
        }
    }
}

// MARK: - CoreGraphics Sanitized Workstation Desktop Renderer

private enum ScreenshotDesktopCanvasRenderer {
    static func makeLiveDesktopRgba(width: Int, height: Int) -> Data {
        let size = CGSize(width: width, height: height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1.0
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(size: size, format: format)
        let image = renderer.image { ctx in
            drawWorkstationScene(in: ctx.cgContext, size: size, isPortrait: height > width)
        }
        return extractRgba8888(from: image, width: width, height: height)
    }

    static func makeGhostSnapshotJpeg(width: Int = 1280, height: Int = 720) -> Data {
        let size = CGSize(width: width, height: height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1.0
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(size: size, format: format)
        let image = renderer.image { ctx in
            drawGhostPreviewDesktop(in: ctx.cgContext, size: size)
        }
        return image.jpegData(compressionQuality: 0.90) ?? Data()
    }

    private static func drawBackgroundGradient(in cg: CGContext, size: CGSize) {
        let space = CGColorSpaceCreateDeviceRGB()
        let colors = [
            UIColor(red: 0.06, green: 0.09, blue: 0.16, alpha: 1).cgColor,
            UIColor(red: 0.04, green: 0.06, blue: 0.11, alpha: 1).cgColor,
            UIColor(red: 0.02, green: 0.03, blue: 0.06, alpha: 1).cgColor
        ] as CFArray
        if let grad = CGGradient(colorsSpace: space, colors: colors, locations: [0.0, 0.55, 1.0]) {
            cg.drawLinearGradient(
                grad,
                start: CGPoint(x: 0, y: 0),
                end: CGPoint(x: size.width, y: size.height),
                options: []
            )
        }
        // Subtle ambient bloom
        let bloomColors = [
            UIColor(red: 0.13, green: 0.36, blue: 0.62, alpha: 0.24).cgColor,
            UIColor(red: 0.04, green: 0.08, blue: 0.16, alpha: 0.0).cgColor
        ] as CFArray
        if let radial = CGGradient(colorsSpace: space, colors: bloomColors, locations: [0.0, 1.0]) {
            cg.drawRadialGradient(
                radial,
                startCenter: CGPoint(x: size.width * 0.78, y: size.height * 0.24),
                startRadius: 10,
                endCenter: CGPoint(x: size.width * 0.78, y: size.height * 0.24),
                endRadius: max(size.width, size.height) * 0.55,
                options: []
            )
        }
    }

    private static func drawWorkstationScene(in cg: CGContext, size: CGSize, isPortrait: Bool) {
        drawBackgroundGradient(in: cg, size: size)

        let pad = round(size.width * 0.045)
        let topClearance = isPortrait ? round(size.height * 0.345) : round(size.height * 0.16)
        let bottomClearance = isPortrait ? round(size.height * 0.160) : round(size.height * 0.12)
        let taskbarH = round(max(48, size.height * 0.030))
        let contentBottom = size.height - bottomClearance - taskbarH - 16
        let usableH = max(400, contentBottom - topClearance)

        if isPortrait {
            let editorH = round(usableH * 0.55)
            let gap = round(size.height * 0.018)
            let termH = max(240, usableH - editorH - gap)

            drawCodeEditorWindow(
                in: cg,
                frame: CGRect(x: pad, y: topClearance, width: size.width - pad * 2, height: editorH),
                scale: size.width / 1080.0
            )
            drawTerminalWindow(
                in: cg,
                frame: CGRect(x: pad, y: topClearance + editorH + gap, width: size.width - pad * 2, height: termH),
                scale: size.width / 1080.0
            )
        } else {
            let gap = round(size.width * 0.02)
            let leftW = round((size.width - pad * 2 - gap) * 0.57)
            let rightW = size.width - pad * 2 - gap - leftW

            drawCodeEditorWindow(
                in: cg,
                frame: CGRect(x: pad, y: topClearance, width: leftW, height: usableH),
                scale: size.width / 1920.0
            )
            drawTerminalWindow(
                in: cg,
                frame: CGRect(x: pad + leftW + gap, y: topClearance, width: rightW, height: usableH),
                scale: size.width / 1920.0
            )
        }

        drawDesktopTaskbar(
            in: cg,
            frame: CGRect(x: 0, y: size.height - bottomClearance - taskbarH, width: size.width, height: taskbarH),
            scale: size.width / (isPortrait ? 1080.0 : 1920.0)
        )
    }

    private static func drawGhostPreviewDesktop(in cg: CGContext, size: CGSize) {
        drawBackgroundGradient(in: cg, size: size)

        // Clean centered CI / Release Runner window with a prominent "Run Tests" button at (880, 452)
        let winRect = CGRect(x: 120, y: 84, width: 1040, height: 520)
        drawWindowFrame(in: cg, rect: winRect, title: "Workspace Runner — Studio Workstation", scale: 1.0)

        let bodyY = winRect.minY + 62
        let lines: [(String, UIColor)] = [
            ("Release Pipeline  ·  v0.3.0", UIColor(white: 0.94, alpha: 1)),
            ("Branch: main   ·   Target: x86_64-pc-windows-msvc", UIColor(white: 0.62, alpha: 1)),
            ("", .clear),
            ("✓  Cargo workspace check passed (0 warnings)", UIColor(red: 0.25, green: 0.85, blue: 0.48, alpha: 1)),
            ("✓  Native v2 TLS 1.3 + QUIC transport verified", UIColor(red: 0.25, green: 0.85, blue: 0.48, alpha: 1)),
            ("✓  12-locale catalog integrity verified", UIColor(red: 0.25, green: 0.85, blue: 0.48, alpha: 1)),
            ("•  Ready to run full integration test suite", UIColor(white: 0.82, alpha: 1))
        ]
        var y = bodyY + 18
        for (idx, item) in lines.enumerated() {
            if !item.0.isEmpty {
                let font: UIFont = idx == 0
                    ? .systemFont(ofSize: 28, weight: .semibold)
                    : (idx == 1 ? .monospacedSystemFont(ofSize: 18, weight: .regular) : .monospacedSystemFont(ofSize: 20, weight: .medium))
                drawText(item.0, at: CGPoint(x: winRect.minX + 36, y: y), font: font, color: item.1)
            }
            y += idx == 0 ? 40 : 34
        }

        // Primary action button centered at (880, 452) inside 1280x720 canvas
        let btnRect = CGRect(x: 786, y: 422, width: 188, height: 60)
        let btnPath = UIBezierPath(roundedRect: btnRect, cornerRadius: 12)
        UIColor(red: 0.13, green: 0.77, blue: 0.37, alpha: 0.22).setFill()
        btnPath.fill()
        UIColor(red: 0.13, green: 0.77, blue: 0.37, alpha: 0.85).setStroke()
        btnPath.lineWidth = 2.0
        btnPath.stroke()

        let btnFont = UIFont.systemFont(ofSize: 22, weight: .semibold)
        let btnStr = NSAttributedString(string: "Run Tests", attributes: [
            .font: btnFont,
            .foregroundColor: UIColor.white
        ])
        let btnSize = btnStr.size()
        btnStr.draw(at: CGPoint(
            x: btnRect.midX - btnSize.width * 0.5,
            y: btnRect.midY - btnSize.height * 0.5
        ))

        // Secondary cancel button to its left
        let cancelRect = CGRect(x: 606, y: 422, width: 156, height: 60)
        let cancelPath = UIBezierPath(roundedRect: cancelRect, cornerRadius: 12)
        UIColor(white: 0.18, alpha: 1).setFill()
        cancelPath.fill()
        let cancelStr = NSAttributedString(string: "Cancel", attributes: [
            .font: UIFont.systemFont(ofSize: 21, weight: .medium),
            .foregroundColor: UIColor(white: 0.76, alpha: 1)
        ])
        let cancelSize = cancelStr.size()
        cancelStr.draw(at: CGPoint(
            x: cancelRect.midX - cancelSize.width * 0.5,
            y: cancelRect.midY - cancelSize.height * 0.5
        ))

        drawDesktopTaskbar(in: cg, frame: CGRect(x: 0, y: size.height - 54, width: size.width, height: 54), scale: 0.9)
    }

    private static func drawWindowFrame(in cg: CGContext, rect: CGRect, title: String, scale: CGFloat) {
        let radius = round(16 * scale)
        let shadowPath = UIBezierPath(roundedRect: rect, cornerRadius: radius)
        cg.saveGState()
        cg.setShadow(offset: CGSize(width: 0, height: 14 * scale), blur: 32 * scale, color: UIColor.black.withAlphaComponent(0.55).cgColor)
        UIColor(red: 0.08, green: 0.09, blue: 0.12, alpha: 0.96).setFill()
        shadowPath.fill()
        cg.restoreGState()

        UIColor(white: 1.0, alpha: 0.12).setStroke()
        shadowPath.lineWidth = max(1, 1.5 * scale)
        shadowPath.stroke()

        // Title bar strip
        let titleH = round(48 * scale)
        let titleRect = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: titleH)
        let titleBar = UIBezierPath(roundedRect: titleRect, byRoundingCorners: [.topLeft, .topRight], cornerRadii: CGSize(width: radius, height: radius))
        UIColor(red: 0.11, green: 0.12, blue: 0.16, alpha: 1.0).setFill()
        titleBar.fill()

        // Hairline separator under title bar
        UIColor(white: 1.0, alpha: 0.08).setFill()
        cg.fill(CGRect(x: rect.minX, y: rect.minY + titleH, width: rect.width, height: max(1, scale)))

        // Window title
        let titleFont = UIFont.systemFont(ofSize: max(13, 18 * scale), weight: .medium)
        drawText(title, at: CGPoint(x: rect.minX + 20 * scale, y: rect.minY + (titleH - titleFont.lineHeight) * 0.5), font: titleFont, color: UIColor(white: 0.85, alpha: 1))

        // Windows-style subtle caption glyph indicators on top-right
        let glyphY = rect.minY + titleH * 0.5
        let rightBase = rect.maxX - 24 * scale
        UIColor(white: 0.55, alpha: 1).setStroke()
        let lineW = max(1.5, 2 * scale)
        // Minimize dash
        let minPath = UIBezierPath()
        minPath.move(to: CGPoint(x: rightBase - 72 * scale, y: glyphY))
        minPath.addLine(to: CGPoint(x: rightBase - 60 * scale, y: glyphY))
        minPath.lineWidth = lineW
        minPath.stroke()
        // Maximize square
        let maxRect = CGRect(x: rightBase - 42 * scale, y: glyphY - 6 * scale, width: 12 * scale, height: 12 * scale)
        let maxPath = UIBezierPath(rect: maxRect)
        maxPath.lineWidth = lineW
        maxPath.stroke()
        // Close X
        let xPath = UIBezierPath()
        xPath.move(to: CGPoint(x: rightBase - 12 * scale, y: glyphY - 6 * scale))
        xPath.addLine(to: CGPoint(x: rightBase, y: glyphY + 6 * scale))
        xPath.move(to: CGPoint(x: rightBase, y: glyphY - 6 * scale))
        xPath.addLine(to: CGPoint(x: rightBase - 12 * scale, y: glyphY + 6 * scale))
        xPath.lineWidth = lineW
        xPath.stroke()
    }

    private static func drawCodeEditorWindow(in cg: CGContext, frame: CGRect, scale: CGFloat) {
        drawWindowFrame(in: cg, rect: frame, title: "transport.rs — VersyxDesk Studio", scale: scale)

        let titleH = round(48 * scale)
        let tabH = round(38 * scale)
        let tabY = frame.minY + titleH + 1

        // Tab strip
        UIColor(red: 0.09, green: 0.10, blue: 0.13, alpha: 1).setFill()
        cg.fill(CGRect(x: frame.minX + 1, y: tabY, width: frame.width - 2, height: tabH))
        UIColor(red: 0.13, green: 0.15, blue: 0.20, alpha: 1).setFill()
        cg.fill(CGRect(x: frame.minX + 1, y: tabY, width: 210 * scale, height: tabH))
        UIColor(red: 0.13, green: 0.77, blue: 0.37, alpha: 1).setFill()
        cg.fill(CGRect(x: frame.minX + 1, y: tabY, width: 210 * scale, height: max(2, 3 * scale)))

        let tabFont = UIFont.monospacedSystemFont(ofSize: max(11, 15 * scale), weight: .medium)
        drawText("transport.rs", at: CGPoint(x: frame.minX + 18 * scale, y: tabY + 9 * scale), font: tabFont, color: .white)
        drawText("encoder.rs", at: CGPoint(x: frame.minX + 232 * scale, y: tabY + 9 * scale), font: tabFont, color: UIColor(white: 0.52, alpha: 1))
        drawText("Cargo.toml", at: CGPoint(x: frame.minX + 380 * scale, y: tabY + 9 * scale), font: tabFont, color: UIColor(white: 0.52, alpha: 1))

        let codeLines: [(String, UIColor)] = [
            ("/// Adaptive QUIC + HEVC 60 FPS desktop stream.", UIColor(red: 0.45, green: 0.54, blue: 0.64, alpha: 1)),
            ("pub struct StreamConfig {", UIColor(red: 0.52, green: 0.76, blue: 0.98, alpha: 1)),
            ("    pub transport: Transport::QuicTls13,", UIColor(white: 0.90, alpha: 1)),
            ("    pub codec: VideoCodec::HevcHardware,", UIColor(white: 0.90, alpha: 1)),
            ("    pub target_fps: u32, // 60 fps locked", UIColor(red: 0.50, green: 0.85, blue: 0.62, alpha: 1)),
            ("    pub text_refinement: true,", UIColor(white: 0.90, alpha: 1)),
            ("}", UIColor(red: 0.52, green: 0.76, blue: 0.98, alpha: 1)),
            ("", .clear),
            ("pub async fn open_session(host: &Host) -> Result<Session> {", UIColor(red: 0.82, green: 0.66, blue: 0.98, alpha: 1)),
            ("    let tls = verify_pinned_fingerprint(&host.cert_sha256)?;", UIColor(white: 0.90, alpha: 1)),
            ("    let conn = quic::connect_0rtt(host.addr, tls).await?;", UIColor(white: 0.90, alpha: 1)),
            ("    conn.negotiate_hevc_profile(Bitrate::Adaptive).await?;", UIColor(white: 0.90, alpha: 1)),
            ("    Ok(Session::ready(conn))", UIColor(red: 0.50, green: 0.85, blue: 0.62, alpha: 1)),
            ("}", UIColor(red: 0.82, green: 0.66, blue: 0.98, alpha: 1))
        ]

        let codeFont = UIFont.monospacedSystemFont(ofSize: max(12, 17 * scale), weight: .regular)
        let lineNumFont = UIFont.monospacedSystemFont(ofSize: max(11, 15 * scale), weight: .regular)
        let rowStep = round(29 * scale)
        var y = tabY + tabH + round(18 * scale)

        cg.saveGState()
        cg.clip(to: frame)
        defer { cg.restoreGState() }

        // Highlight active editor line only when cleanly inside window bounds
        let maxVisibleRows = max(0, Int((frame.maxY - 14 * scale - y) / rowStep))
        let activeRowIdx = min(10, max(0, maxVisibleRows - 2))
        if activeRowIdx < codeLines.count {
            let activeLineRect = CGRect(
                x: frame.minX + 2,
                y: y + rowStep * CGFloat(activeRowIdx) - 4 * scale,
                width: frame.width - 4,
                height: rowStep
            )
            if activeLineRect.maxY <= frame.maxY - 10 * scale {
                UIColor(red: 0.16, green: 0.25, blue: 0.38, alpha: 0.35).setFill()
                cg.fill(activeLineRect)
            }
        }

        for (idx, entry) in codeLines.enumerated() {
            if y + rowStep > frame.maxY - 14 * scale { break }
            drawText(String(format: "%2d", idx + 1), at: CGPoint(x: frame.minX + 18 * scale, y: y + 1), font: lineNumFont, color: UIColor(white: 0.35, alpha: 1))
            if !entry.0.isEmpty {
                drawText(entry.0, at: CGPoint(x: frame.minX + 58 * scale, y: y), font: codeFont, color: entry.1)
            }
            y += rowStep
        }
    }

    private static func drawTerminalWindow(in cg: CGContext, frame: CGRect, scale: CGFloat) {
        drawWindowFrame(in: cg, rect: frame, title: "PowerShell 7 — C:\\workspace\\app", scale: scale)

        let titleH = round(48 * scale)
        let termFont = UIFont.monospacedSystemFont(ofSize: max(12, 17 * scale), weight: .regular)
        let rowStep = round(28 * scale)
        var y = frame.minY + titleH + round(18 * scale)

        let lines: [(String, UIColor)] = [
            ("PS C:\\workspace\\app> cargo test --release", UIColor(red: 0.55, green: 0.80, blue: 1.0, alpha: 1)),
            ("   Compiling core v0.3.0 (release)", UIColor(white: 0.65, alpha: 1)),
            ("   Finished `release` profile in 4.18s", UIColor(red: 0.25, green: 0.85, blue: 0.48, alpha: 1)),
            ("     Running unittests (148 tests)", UIColor(white: 0.80, alpha: 1)),
            ("test result: ok. 148 passed; 0 failed", UIColor(red: 0.25, green: 0.85, blue: 0.48, alpha: 1)),
            ("", .clear),
            ("PS C:\\workspace\\app> docker ps --format table", UIColor(red: 0.55, green: 0.80, blue: 1.0, alpha: 1)),
            ("NAME            STATUS          PORTS", UIColor(white: 0.56, alpha: 1)),
            ("api-gateway     Up 6 days       443/tcp", UIColor(white: 0.88, alpha: 1)),
            ("postgres-main   Up 6 days       5432/tcp", UIColor(white: 0.88, alpha: 1)),
            ("redis-cache     Up 6 days       6379/tcp", UIColor(white: 0.88, alpha: 1)),
            ("PS C:\\workspace\\app> _", UIColor(red: 0.25, green: 0.85, blue: 0.48, alpha: 1))
        ]

        for entry in lines {
            if y + rowStep > frame.maxY - 12 * scale { break }
            if !entry.0.isEmpty {
                drawText(entry.0, at: CGPoint(x: frame.minX + 20 * scale, y: y), font: termFont, color: entry.1)
            }
            y += rowStep
        }
    }

    private static func drawDesktopTaskbar(in cg: CGContext, frame: CGRect, scale: CGFloat) {
        UIColor(red: 0.08, green: 0.09, blue: 0.12, alpha: 0.92).setFill()
        cg.fill(frame)
        UIColor(white: 1.0, alpha: 0.10).setFill()
        cg.fill(CGRect(x: frame.minX, y: frame.minY, width: frame.width, height: max(1, scale)))

        // Centered clean geometric app icon tiles (no third-party logos)
        let iconSize = round(min(frame.height * 0.58, 34 * scale))
        let iconGap = round(14 * scale)
        let colors: [UIColor] = [
            UIColor(red: 0.20, green: 0.56, blue: 0.95, alpha: 1),
            UIColor(red: 0.18, green: 0.72, blue: 0.46, alpha: 1),
            UIColor(red: 0.42, green: 0.46, blue: 0.56, alpha: 1),
            UIColor(red: 0.92, green: 0.62, blue: 0.20, alpha: 1),
            UIColor(red: 0.58, green: 0.42, blue: 0.92, alpha: 1)
        ]
        let totalW = CGFloat(colors.count) * iconSize + CGFloat(colors.count - 1) * iconGap
        var x = frame.midX - totalW * 0.5
        let y = frame.midY - iconSize * 0.5
        for (idx, color) in colors.enumerated() {
            let rect = CGRect(x: x, y: y, width: iconSize, height: iconSize)
            let p = UIBezierPath(roundedRect: rect, cornerRadius: round(iconSize * 0.24))
            color.withAlphaComponent(0.88).setFill()
            p.fill()
            if idx == 0 || idx == 1 {
                let dot = UIBezierPath(roundedRect: CGRect(x: rect.midX - 6 * scale, y: frame.maxY - 5 * scale, width: 12 * scale, height: 3 * scale), cornerRadius: 1.5)
                UIColor(white: 0.85, alpha: 0.9).setFill()
                dot.fill()
            }
            x += iconSize + iconGap
        }

        let clockFont = UIFont.monospacedSystemFont(ofSize: max(12, 16 * scale), weight: .medium)
        drawText("09:41", at: CGPoint(x: frame.maxX - 76 * scale, y: frame.midY - clockFont.lineHeight * 0.5), font: clockFont, color: UIColor(white: 0.82, alpha: 1))
    }

    private static func drawText(_ text: String, at origin: CGPoint, font: UIFont, color: UIColor) {
        let attr = NSAttributedString(string: text, attributes: [
            .font: font,
            .foregroundColor: color
        ])
        attr.draw(at: origin)
    }

    private static func extractRgba8888(from image: UIImage, width: Int, height: Int) -> Data {
        var bytes = Data(count: width * height * 4)
        guard let cgImage = image.cgImage else { return bytes }
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        bytes.withUnsafeMutableBytes { raw in
            guard let ptr = raw.baseAddress,
                  let ctx = CGContext(
                      data: ptr,
                      width: width,
                      height: height,
                      bitsPerComponent: 8,
                      bytesPerRow: width * 4,
                      space: colorSpace,
                      bitmapInfo: bitmapInfo
                  )
            else { return }
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        return bytes
    }
}

// MARK: - In-Memory Showcase Stores & Bridge Decorator

private final class ScreenshotKeychainStore: KeychainStoreProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var hosts: [String: SavedHostSecrets] = [:]
    private var companions: [String: SavedCompanionSecrets] = [:]

    func saveSecrets(_ secrets: SavedHostSecrets, forHostId hostId: String) throws {
        lock.lock(); defer { lock.unlock() }
        hosts[hostId] = secrets
    }

    func loadSecrets(forHostId hostId: String) throws -> SavedHostSecrets? {
        lock.lock(); defer { lock.unlock() }
        return hosts[hostId]
    }

    func deleteSecrets(forHostId hostId: String) throws {
        lock.lock(); defer { lock.unlock() }
        hosts.removeValue(forKey: hostId)
    }

    func saveCompanionSecrets(_ secrets: SavedCompanionSecrets, forCompanionId companionId: String) throws {
        lock.lock(); defer { lock.unlock() }
        companions[companionId] = secrets
    }

    func loadCompanionSecrets(forCompanionId companionId: String) throws -> SavedCompanionSecrets? {
        lock.lock(); defer { lock.unlock() }
        return companions[companionId]
    }

    func deleteCompanionSecrets(forCompanionId companionId: String) throws {
        lock.lock(); defer { lock.unlock() }
        companions.removeValue(forKey: companionId)
    }

    func deleteAllSecrets() throws {
        lock.lock(); defer { lock.unlock() }
        hosts.removeAll()
        companions.removeAll()
    }
}

private final class ScreenshotBiometricAuth: BiometricAuthProtocol, @unchecked Sendable {
    func availableBiometry() -> BiometryKind { .faceID }
    func authenticate(reason: String, allowPasscodeFallback: Bool) async throws {}
}

private final class ScreenshotCatalogStorage: CatalogStorageProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var doc: MobileCatalogDocument?

    init(initial: MobileCatalogDocument) {
        self.doc = initial
    }

    func loadCatalog() throws -> MobileCatalogDocument? {
        lock.lock(); defer { lock.unlock() }
        return doc
    }

    func saveCatalog(_ catalog: MobileCatalogDocument) throws {
        lock.lock(); defer { lock.unlock() }
        doc = catalog
    }
}

private final class ScreenshotKeymapStorage: KeymapStorageProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var profiles: [KeymapProfileModel]?

    func loadProfiles() throws -> [KeymapProfileModel]? {
        lock.lock(); defer { lock.unlock() }
        return profiles
    }

    func saveProfiles(_ profiles: [KeymapProfileModel]) throws {
        lock.lock(); defer { lock.unlock() }
        self.profiles = profiles
    }
}

private final class ScreenshotSessionDriver: DesktopSessionDriverProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var nextId: UInt64 = 100
    private var nextFrameSeq: UInt64 = 1
    private weak var observer: DesktopSessionObserverProtocol?
    private let desktopWidth: UInt32
    private let desktopHeight: UInt32
    private let desktopRgba: Data

    init(
        observer: DesktopSessionObserverProtocol,
        desktopWidth: UInt32,
        desktopHeight: UInt32,
        desktopRgba: Data
    ) {
        self.observer = observer
        self.desktopWidth = desktopWidth
        self.desktopHeight = desktopHeight
        self.desktopRgba = desktopRgba
    }

    func emitDesktopFrame() {
        lock.lock()
        let seq = nextFrameSeq
        nextFrameSeq += 1
        let obs = observer
        lock.unlock()
        obs?.onRgbaFrame(
            RgbaFrameModel(
                monitorIndex: 0,
                width: desktopWidth,
                height: desktopHeight,
                seq: seq,
                rgba: desktopRgba
            )
        )
    }

    func disconnect() {}
    func setNetworkChanged() {}
    func sendMouse(x: Int32, y: Int32, buttonMask: UInt32) {}
    func sendWheel(x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16) {}
    func sendMonitorMouse(monitorIndex: UInt32, x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16) {}
    @discardableResult func sendRelativeMouse(dx: Int32, dy: Int32, buttonMask: UInt8, deltaY: Int16, deltaX: Int16) -> Bool { true }
    func sendTouchEvent(monitorIndex: UInt32, contacts: [TouchContactModel]) throws {}
    func sendGamepadEvent(_ report: GamepadReportModel) throws {}
    @discardableResult func sendPenEvent(_ event: PenEventModel) -> Bool { true }
    func sendKey(keysym: UInt32, pressed: Bool) {}
    func sendKeyName(_ keyName: String, pressed: Bool) throws {}
    func sendText(_ text: String) {}
    func sendHotkey(_ keys: [String]) throws {}
    func sendClipboardText(_ text: String) {}
    func sendClipboardImage(pngBytes: Data) throws {}
    func selectMonitor(_ monitorIndex: UInt32) {}
    func requestKeyframe() {
        emitDesktopFrame()
    }
    func setAudioEnabled(_ enabled: Bool) {}
    func setVideoCodecConfig(_ config: VideoCodecConfigModel) throws {}
    func reportVideoDecodeOk() {}
    @discardableResult func reportVideoDecodeError(monitorIndex: UInt32) throws -> VideoCodecModeModel { .hevc }
    func setPrivacyCurtain(enabled: Bool, lockLocalInput: Bool) throws {}
    @discardableResult func sendLaserMove(monitorIndex: UInt32, x: Int32, y: Int32, colorRgb: UInt32) -> Bool { true }
    @discardableResult func sendLaserOff() -> Bool { true }
    @discardableResult func sendAnnotationStroke(strokeId: UInt64, monitorIndex: UInt32, colorRgb: UInt32, thicknessPx: UInt8, points: [AnnotationPointModel], finished: Bool) -> Bool { true }
    @discardableResult func sendAnnotationClear() -> Bool { true }
    func sendSupportChat(text: String, clientMsgId: String?) throws {}
    func shellOpen(shellId: UInt32, kind: RemoteShellKindModel, cols: UInt16, rows: UInt16, initialCwd: String?) throws {}
    func shellResize(shellId: UInt32, cols: UInt16, rows: UInt16) throws {}
    func shellClose(shellId: UInt32) throws {}
    func shellSendInput(shellId: UInt32, data: Data) throws {}
    func requestPowerAction(_ action: PowerActionKindModel) async throws -> PowerActionResultModel {
        PowerActionResultModel(ok: true, action: action, message: "OK")
    }
    func requestDisplayModes(monitorIndex: UInt32) async throws -> DisplayModeResponseModel {
        DisplayModeResponseModel(ok: true, monitorIndex: monitorIndex)
    }
    func applyDisplayMode(monitorIndex: UInt32, width: UInt32, height: UInt32, refreshHz: UInt32?, dpiScalePct: UInt32?, autoRestoreOnDisconnect: Bool) async throws -> DisplayModeResponseModel {
        DisplayModeResponseModel(ok: true, monitorIndex: monitorIndex)
    }
    func confirmDisplayMode(monitorIndex: UInt32) async throws -> DisplayModeResponseModel {
        DisplayModeResponseModel(ok: true, monitorIndex: monitorIndex)
    }
    func restoreDisplayMode(monitorIndex: UInt32) async throws -> DisplayModeResponseModel {
        DisplayModeResponseModel(ok: true, monitorIndex: monitorIndex)
    }
    func browseRemoteRoots() async throws -> FileBrowserResponseModel {
        FileBrowserResponseModel(ok: true, allowed: true)
    }
    func browseRemoteDir(path: String) async throws -> FileBrowserResponseModel {
        FileBrowserResponseModel(ok: true, allowed: true, currentPath: path)
    }
    func createRemoteDir(parentPath: String, name: String) async throws -> FileBrowserResponseModel {
        FileBrowserResponseModel(ok: true, allowed: true, currentPath: parentPath)
    }
    func renameRemoteEntry(path: String, newName: String) async throws -> FileBrowserResponseModel {
        FileBrowserResponseModel(ok: true, allowed: true)
    }
    func deleteRemoteEntry(path: String) async throws -> FileBrowserResponseModel {
        FileBrowserResponseModel(ok: true, allowed: true)
    }
    func walkRemoteFolder(baseDir: String?, folderName: String, cursor: UInt32, maxEntries: UInt16) async throws -> FileBrowserResponseModel {
        FileBrowserResponseModel(ok: true, allowed: true)
    }
    func allocateTransferId() -> UInt64 {
        lock.lock(); defer { lock.unlock() }
        nextId += 1
        return nextId
    }
    func uploadFileChunked(transferId: UInt64, localPath: String, filename: String, remoteDir: String?, relativePath: String?, observer: FileTransferObserverProtocol?) async throws -> ChunkedTransferResultModel {
        ChunkedTransferResultModel(transferId: transferId, bytesTransferred: 0, totalBytes: 0)
    }
    func downloadFileChunked(transferId: UInt64, remoteFilename: String, remoteDir: String?, localDestPath: String, observer: FileTransferObserverProtocol?) async throws -> ChunkedTransferResultModel {
        ChunkedTransferResultModel(transferId: transferId, bytesTransferred: 0, totalBytes: 0)
    }
    func cancelFileTransfer(transferId: UInt64) throws {}
}

private final class ScreenshotCompanionDriver: CompanionClientDriverProtocol, @unchecked Sendable {
    private let copy: ScreenshotDemoCopy
    private let snapshotJpeg: Data

    init(localeBcp47: String, snapshotJpeg: Data) {
        self.copy = ScreenshotDemoCopy.forLocale(localeBcp47)
        self.snapshotJpeg = snapshotJpeg
    }

    func meta() -> CompanionSessionMetaModel {
        CompanionSessionMetaModel(
            deviceId: "cdev-showcase-01",
            deviceLabel: "iPhone",
            desktopVersion: "0.3.0",
            desktopName: "Studio Workstation",
            expiresInSecs: 3600,
            certSha256Hex: String(repeating: "a", count: 64)
        )
    }

    func startEventsStream(observer: CompanionObserverProtocol) async throws {}
    func stopEventsStream() {}
    func logout() async throws {}

    func summaryJson() async throws -> String {
        let dto = CompanionSummaryDTO(
            desktopVersion: "0.3.0",
            desktopName: "Studio Workstation",
            vaultLocked: false,
            hosts: [
                CompanionHostDTO(id: "host-workstation", name: "Studio Workstation", protocol: "native", connected: true),
                CompanionHostDTO(id: "host-build", name: "Build Server", protocol: "native", connected: false)
            ],
            sessions: [
                CompanionSessionDTO(
                    sessionId: "sess-workstation",
                    hostId: "host-workstation",
                    hostName: "Studio Workstation",
                    protocol: "native",
                    connected: true,
                    width: 1280,
                    height: 720,
                    controlMode: "copilot",
                    mcpApprovalMode: "prompt",
                    activeTransport: "quic",
                    activeAgentRunCount: 1,
                    pendingApprovalCount: 1,
                    watcherCount: 1
                )
            ],
            activeRuns: [
                CompanionAgentRunDTO(
                    runId: "run-live-1",
                    sessionId: "sess-workstation",
                    goal: copy.threadTitle,
                    status: "awaiting_approval",
                    agentLabel: "Agent 1",
                    provider: "anthropic",
                    model: "claude-sonnet",
                    threadId: "thread-health",
                    steps: [
                        CompanionAgentStepDTO(id: "s1", stepNumber: 1, status: "completed", actionSummary: "Inspect workspace"),
                        CompanionAgentStepDTO(id: "s2", stepNumber: 2, status: "awaiting_approval", actionSummary: copy.approvalActionSummary)
                    ]
                )
            ],
            pendingApprovals: [
                CompanionApprovalDTO(
                    kind: .agentStep,
                    sessionId: "sess-workstation",
                    hostId: "host-workstation",
                    hostName: "Studio Workstation",
                    itemId: "step-run-tests",
                    runId: "run-live-1",
                    agentLabel: "Agent 1",
                    label: copy.approvalLabel,
                    actionSummary: copy.approvalActionSummary,
                    timestamp: "2026-12-31T09:41:00Z",
                    desktopWidth: 1280,
                    desktopHeight: 720,
                    action: CompanionActionPreviewDTO(
                        type: "click",
                        x: 880,
                        y: 452,
                        button: "left",
                        resolvedX: 880,
                        resolvedY: 452,
                        resolvedRect: CompanionUiRectDTO(x: 786, y: 422, width: 188, height: 60),
                        resolvedLabel: "Run Tests"
                    ),
                    actionMeta: CompanionActionPreviewMetaDTO(willSubmit: true),
                    snapshotPath: "/companion/v1/sessions/sess-workstation/snapshot"
                )
            ],
            recentAlerts: []
        )
        return encodeJson(dto)
    }

    func listThreadsJson(hostId: String?, includeArchived: Bool) async throws -> String {
        let threads = [
            CompanionThreadSummaryDTO(
                id: "thread-health",
                hostId: "host-workstation",
                title: copy.threadTitle,
                archived: false,
                messageCount: 2,
                updatedAt: "2026-12-31T09:41:00Z",
                lastMessagePreview: copy.threadPrompt
            )
        ]
        return encodeJson(threads)
    }

    func createThreadJson(hostId: String, title: String?) async throws -> String {
        try await getThreadJson(threadId: "thread-health")
    }

    func getThreadJson(threadId: String) async throws -> String {
        let detail = CompanionThreadDetailDTO(
            id: "thread-health",
            hostId: "host-workstation",
            title: copy.threadTitle,
            messages: [
                CompanionMessageDTO(
                    id: "msg-user-1",
                    threadId: "thread-health",
                    role: "user",
                    content: copy.threadPrompt,
                    createdAt: "2026-12-31T09:40:12Z"
                ),
                CompanionMessageDTO(
                    id: "msg-assistant-1",
                    threadId: "thread-health",
                    role: "assistant",
                    content: copy.threadReplyMarkdown,
                    createdAt: "2026-12-31T09:40:21Z",
                    runId: "run-completed-1",
                    agentLabel: "Agent 1",
                    model: "claude-sonnet",
                    executionSummary: CompanionExecutionSummaryDTO(
                        runId: "run-completed-1",
                        status: "completed",
                        stepCount: 2,
                        toolCallCount: 4,
                        durationMs: 9000
                    )
                )
            ]
        )
        return encodeJson(detail)
    }

    func branchThreadJson(threadId: String, messageId: String, title: String?) async throws -> String {
        try await getThreadJson(threadId: threadId)
    }

    func sendThreadMessageJson(threadId: String, requestJson: String) async throws -> String {
        "{\"runId\":\"run-live-1\",\"sessionId\":\"sess-workstation\",\"status\":\"running\"}"
    }

    func listPlaybooksJson(hostId: String?) async throws -> String {
        let list = [
            CompanionPlaybookDTO(
                id: "pb-health",
                name: copy.playbook1Name,
                description: copy.playbook1Desc,
                hostId: "host-workstation",
                builtin: true
            ),
            CompanionPlaybookDTO(
                id: "pb-build",
                name: copy.playbook2Name,
                description: copy.playbook2Desc,
                hostId: "host-workstation",
                builtin: false
            )
        ]
        return encodeJson(list)
    }

    func runPlaybookJson(playbookId: String, requestJson: String) async throws -> String { "{\"ok\":true}" }
    func listRunsJson(sessionId: String?, includeHistory: Bool) async throws -> String { "{\"history\":[]}" }
    func getCoopJson(sessionId: String) async throws -> String {
        "{\"inputEpoch\":3,\"revision\":1,\"board\":{\"notes\":[],\"claims\":[],\"recentPeerActions\":[]}}"
    }
    func postCoopNoteJson(sessionId: String, text: String, author: String?) async throws -> String { "{\"ok\":true}" }
    func listApprovalsJson() async throws -> String { "[]" }

    func getSnapshot(sessionId: String, maxWidth: UInt32?, format: String?, withGrid: Bool) async throws -> CompanionSnapshotModel {
        CompanionSnapshotModel(
            bytes: snapshotJpeg,
            contentType: "image/jpeg",
            desktopWidth: 1280,
            desktopHeight: 720,
            frameSeq: 1,
            inputEpoch: 3
        )
    }

    func resolveApproval(kind: CompanionApprovalKindModel, sessionId: String?, itemId: String, approved: Bool) async throws {}
    func takeOverSessionJson(sessionId: String) async throws -> String { "{\"ok\":true}" }
    func stopRunsJson(sessionId: String?, runId: String?, all: Bool) async throws -> String { "{\"ok\":true}" }

    private func encodeJson<T: Encodable>(_ value: T) -> String {
        let encoder = JSONEncoder()
        guard let data = try? encoder.encode(value) else { return "{}" }
        return String(decoding: data, as: UTF8.self)
    }
}

/// Delegates all pure-Rust UniFFI localization, viewport math, and validation to `UniFfiCoreBridge`,
/// while serving deterministic sanitized session, reachability, and Companion state for screenshots.
private final class ScreenshotCoreBridge: VersyxCoreBridgeProtocol, @unchecked Sendable {
    private let real = UniFfiCoreBridge()
    private let localeBcp47: String
    private let desktopWidth: UInt32
    private let desktopHeight: UInt32
    private let desktopRgba: Data
    private let ghostSnapshotJpeg: Data

    init(localeBcp47: String, desktopWidth: UInt32, desktopHeight: UInt32) {
        self.localeBcp47 = localeBcp47
        self.desktopWidth = desktopWidth
        self.desktopHeight = desktopHeight
        self.desktopRgba = ScreenshotDesktopCanvasRenderer.makeLiveDesktopRgba(
            width: Int(desktopWidth),
            height: Int(desktopHeight)
        )
        self.ghostSnapshotJpeg = ScreenshotDesktopCanvasRenderer.makeGhostSnapshotJpeg()
    }

    func initializeCore() -> String { real.initializeCore() }
    func coreVersion() -> String { real.coreVersion() }
    func parseVersyxUri(_ raw: String) throws -> ParsedVersyxUri { try real.parseVersyxUri(raw) }
    func normalizeCertFingerprint(_ raw: String) throws -> String { try real.normalizeCertFingerprint(raw) }
    func discoverNearbyHosts(timeoutMs: UInt64) async -> [DiscoveredHostModel] { [] }

    func probeHostsReachability(targets: [ReachabilityTargetModel], timeoutMs: UInt64?) async -> [HostReachabilityModel] {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        return targets.map { t in
            switch t.hostId {
            case "host-workstation":
                return HostReachabilityModel(hostId: t.hostId, state: .online, latencyMs: 6, checkedAtMs: nowMs)
            case "host-build":
                return HostReachabilityModel(hostId: t.hostId, state: .online, latencyMs: 11, checkedAtMs: nowMs)
            default:
                return HostReachabilityModel(hostId: t.hostId, state: .sleeping, latencyMs: nil, checkedAtMs: nowMs)
            }
        }
    }

    func probeSshHostKey(jumpHost: String, jumpPort: UInt16, timeoutMs: UInt64) async throws -> SshHostKeyProbeModel {
        SshHostKeyProbeModel(jumpHost: jumpHost, jumpPort: jumpPort, algorithm: "ssh-ed25519", fingerprintSha256: "SHA256:ShowcaseDemoFingerprint")
    }

    func sendWakeOnLan(macAddress: String, broadcastOverride: String?) throws -> WolDispatchResult {
        WolDispatchResult(macAddress: macAddress, broadcastTargets: ["255.255.255.255"])
    }

    func decryptBackupArchive(rawBytes: Data, passphrase: String) throws -> BackupImportBundle {
        try real.decryptBackupArchive(rawBytes: rawBytes, passphrase: passphrase)
    }

    func createEncryptedBackupArchive(payload: BackupExportPayload, passphrase: String) throws -> Data {
        try real.createEncryptedBackupArchive(payload: payload, passphrase: passphrase)
    }

    func parseAnnexBAccessUnit(codec: ActiveVideoCodecModel, annexB: Data) throws -> ParsedAccessUnitModel {
        try real.parseAnnexBAccessUnit(codec: codec, annexB: annexB)
    }

    func computeViewportLayout(viewportW: Float, viewportH: Float, desktopW: UInt32, desktopH: UInt32, scaleMode: ViewportScaleModeModel, zoom: Float, panX: Float, panY: Float, bottomInsetH: Float) -> ViewportLayoutModel {
        real.computeViewportLayout(viewportW: viewportW, viewportH: viewportH, desktopW: desktopW, desktopH: desktopH, scaleMode: scaleMode, zoom: zoom, panX: panX, panY: panY, bottomInsetH: bottomInsetH)
    }

    func computePinchZoomPan(viewportW: Float, viewportH: Float, desktopW: UInt32, desktopH: UInt32, scaleMode: ViewportScaleModeModel, currentZoom: Float, currentPanX: Float, currentPanY: Float, targetZoom: Float, focusX: Float, focusY: Float, bottomInsetH: Float) -> ViewportTransformModel {
        real.computePinchZoomPan(viewportW: viewportW, viewportH: viewportH, desktopW: desktopW, desktopH: desktopH, scaleMode: scaleMode, currentZoom: currentZoom, currentPanX: currentPanX, currentPanY: currentPanY, targetZoom: targetZoom, focusX: focusX, focusY: focusY, bottomInsetH: bottomInsetH)
    }

    func viewportPointToDesktop(viewX: Float, viewY: Float, layout: ViewportLayoutModel) -> DesktopPointModel {
        real.viewportPointToDesktop(viewX: viewX, viewY: viewY, layout: layout)
    }

    func computeKeyboardSafePan(viewportW: Float, viewportH: Float, keyboardInsetH: Float, toolbarH: Float, cursorDesktopX: Int32, cursorDesktopY: Int32, layout: ViewportLayoutModel) -> ViewportTransformModel {
        real.computeKeyboardSafePan(viewportW: viewportW, viewportH: viewportH, keyboardInsetH: keyboardInsetH, toolbarH: toolbarH, cursorDesktopX: cursorDesktopX, cursorDesktopY: cursorDesktopY, layout: layout)
    }

    func defaultMobileKeyDeck() -> [ShortcutButtonModel] { real.defaultMobileKeyDeck() }
    func validateKeyDeckEntry(_ entry: ShortcutButtonModel) throws -> ShortcutButtonModel { try real.validateKeyDeckEntry(entry) }
    func defaultKeymapPresets() -> [KeymapProfileModel] { real.defaultKeymapPresets() }
    func validateKeymapProfile(_ profile: KeymapProfileModel) throws -> KeymapProfileModel { try real.validateKeymapProfile(profile) }
    func importKeymapProfileJson(_ json: String) throws -> KeymapProfileModel { try real.importKeymapProfileJson(json) }
    func exportKeymapProfileJson(_ profile: KeymapProfileModel) throws -> String { try real.exportKeymapProfileJson(profile) }
    func hashClipboardImageRgbaSha256(pngBytes: Data) throws -> String { try real.hashClipboardImageRgbaSha256(pngBytes: pngBytes) }
    func encodeTerminalKeystroke(key: String, keyChar: String?, ctrl: Bool, alt: Bool, shift: Bool) -> Data? {
        real.encodeTerminalKeystroke(key: key, keyChar: keyChar, ctrl: ctrl, alt: alt, shift: shift)
    }

    func supportedLocales(uiLocaleBcp47: String) -> [LocaleInfoModel] { real.supportedLocales(uiLocaleBcp47: uiLocaleBcp47) }
    func systemDefaultLabel(uiLocaleBcp47: String, detectedOsBcp47: String) -> String {
        real.systemDefaultLabel(uiLocaleBcp47: uiLocaleBcp47, detectedOsBcp47: detectedOsBcp47)
    }
    func resolveOsLocale(_ osTag: String) -> String { real.resolveOsLocale(osTag) }
    func translate(localeBcp47: String, key: String) -> String? { real.translate(localeBcp47: localeBcp47, key: key) }
    func translateFormatted(localeBcp47: String, key: String, args: [(String, String)]) -> String? {
        real.translateFormatted(localeBcp47: localeBcp47, key: key, args: args)
    }
    func translatePlural(localeBcp47: String, key: String, count: UInt64, args: [(String, String)]) -> String? {
        real.translatePlural(localeBcp47: localeBcp47, key: key, count: count, args: args)
    }

    func connectSession(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> DesktopSessionDriverProtocol {
        let w = desktopWidth
        let h = desktopHeight
        let rgba = desktopRgba
        let driver = ScreenshotSessionDriver(
            observer: observer,
            desktopWidth: w,
            desktopHeight: h,
            desktopRgba: rgba
        )

        DispatchQueue.global(qos: .userInteractive).asyncAfter(deadline: .now() + 0.04) {
            let monitors = [
                MonitorInfoModel(index: 0, name: "Display 1", x: 0, y: 0, width: w, height: h, isPrimary: true, isHdr: false),
                MonitorInfoModel(index: 1, name: "Display 2", x: Int32(w), y: 0, width: 2560, height: 1440, isPrimary: false, isHdr: true)
            ]
            let caps = SessionCapabilitiesModel(
                protocol: .native,
                width: w,
                height: h,
                hostName: spec.host.name,
                hostVersion: "0.3.0",
                monitors: monitors,
                activeMonitor: 0,
                activeTransport: .quic,
                tokenRole: .owner,
                inputAllowed: true,
                clipboardAllowed: true,
                filesAllowed: true,
                audioSupported: true,
                audioAllowed: true,
                clipboardImageSupported: true,
                cursorShapeSupported: true,
                multiMonitorSupported: true,
                fileTransferV2Supported: true,
                maxChunkedFileBytes: 2_147_483_648,
                powerActionsSupported: true,
                powerActionsAllowed: true,
                videoH264Supported: true,
                videoHevcSupported: true,
                relativeMouseSupported: true,
                penInputSupported: true,
                touchInputSupported: true,
                gamepadSupported: true,
                gamepadAllowed: true,
                gamepadDriverAvailable: true,
                mobileAbrSupported: true,
                displayResizeSupported: true,
                displayResizeAllowed: true,
                privacyCurtainSupported: true,
                privacyCurtainAllowed: true,
                annotationsSupported: true,
                annotationsAllowed: true,
                supportChatSupported: true,
                supportChatAllowed: true,
                remoteShellSupported: true,
                remoteShellAllowed: true,
                fileBrowserSupported: true,
                fileBrowserAllowed: true
            )
            observer.onStateChanged(.connected)
            observer.onReady(caps)
            observer.onAudioStatus(AudioStatusModel(supported: true, allowed: true, active: true))
            observer.onVideoCodecStatus(
                VideoCodecStatusModel(
                    activeCodec: .hevc,
                    hardwareAccelerated: true,
                    encoderName: "HEVC HW",
                    targetBitrateKbps: 14_200,
                    losslessTextRefinement: true,
                    h264Supported: true,
                    hevcSupported: true,
                    hdrActive: false,
                    lowBandwidthProfile: false,
                    effectiveFps: 60
                )
            )
            observer.onTelemetry(
                SessionTelemetryModel(
                    rttMs: 6,
                    fps: 60.0,
                    rxBytesPerSec: 1_775_000,
                    audioBytesPerSec: 16_000,
                    hostCpuPercent: 24.0,
                    hostRamUsedMb: 15_760,
                    hostRamTotalMb: 32_768,
                    hostRamPercent: 48.0,
                    quicLostPackets: 0,
                    quicCwndBytes: 262_144
                )
            )
            driver.emitDesktopFrame()
            // Re-emit once after initial scenePhase `.inactive -> .active` transition settles.
            DispatchQueue.global(qos: .userInteractive).asyncAfter(deadline: .now() + 0.35) {
                driver.emitDesktopFrame()
            }
        }
        return driver
    }

    func connectCompanion(spec: CompanionConnectionSpec) async throws -> CompanionClientDriverProtocol {
        ScreenshotCompanionDriver(localeBcp47: localeBcp47, snapshotJpeg: ghostSnapshotJpeg)
    }

    func makeOpusDecoder() throws -> OpusDecoderDriverProtocol {
        throw CoreBridgeError.codec("Audio engine bypassed in screenshot showcase")
    }

    func makeTerminalEmulator(cols: UInt16, rows: UInt16) -> TerminalEmulatorDriverProtocol {
        real.makeTerminalEmulator(cols: cols, rows: rows)
    }
}

// MARK: - Root Screenshot Showcase Harness (`#if DEBUG` Only)

private enum ShowcaseRootTab: Hashable {
    case targets
    case companion
}

private enum ShowcaseSheet: String, Identifiable {
    case copilotThread
    case addPcPairing
    case securityVault

    var id: String { rawValue }
}

@MainActor
private final class WeakSessionVmBox {
    weak var value: SessionViewModel?
}

@MainActor
struct ScreenshotShowcaseRootView: View {
    let config: ScreenshotShowcaseConfig

    private let coreBridge: ScreenshotCoreBridge
    private let shareInbox: ShareInboxService
    private let demoSessionSpec: HostConnectionSpec
    private let demoPairingDraft: ParsedHostPairing
    private let demoTransfers: [ActiveTransferItem]
    private let sessionVmBox = WeakSessionVmBox()

    @StateObject private var vault: VaultCoordinator
    @StateObject private var store: MissionControlStore
    @StateObject private var l10n: LocalizationStore
    @StateObject private var keymapStore: KeymapProfileStore
    @StateObject private var companionStore: CompanionStore

    @State private var activeScreen: ScreenshotScreenId
    @State private var selectedTab: ShowcaseRootTab = .targets
    @State private var activeShowcaseSheet: ShowcaseSheet? = nil
    @State private var dummyPendingShareBatchId: String? = nil
    @State private var activeSessionLaunchId: UUID = UUID()

    init(config: ScreenshotShowcaseConfig) {
        self.config = config
        let isPad = UIDevice.current.userInterfaceIdiom == .pad
        let desktopW: UInt32 = isPad ? 1536 : 1080
        let desktopH: UInt32 = isPad ? 2048 : 2340

        let bridge = ScreenshotCoreBridge(
            localeBcp47: config.localeBcp47,
            desktopWidth: desktopW,
            desktopHeight: desktopH
        )
        _ = bridge.initializeCore()

        let copy = ScreenshotDemoCopy.forLocale(config.localeBcp47)
        let certFp = String(repeating: "a", count: 64)
        let workstation = SavedHostMetadata(
            id: "host-workstation",
            name: "Studio Workstation",
            description: copy.workstationDesc,
            protocol: .native,
            hostname: "192.0.2.10",
            port: 4685,
            pinnedCertSha256: certFp,
            transportMode: .auto,
            macAddress: "02:00:5E:10:00:01",
            width: desktopW,
            height: desktopH,
            enableAudio: true,
            enableMobileAbr: true,
            tags: ["work"]
        )
        let buildServer = SavedHostMetadata(
            id: "host-build",
            name: "Build Server",
            description: copy.buildServerDesc,
            protocol: .native,
            hostname: "192.0.2.24",
            port: 4685,
            pinnedCertSha256: String(repeating: "b", count: 64),
            transportMode: .auto,
            enableAudio: true,
            enableMobileAbr: true,
            tags: ["infra"]
        )
        let homePc = SavedHostMetadata(
            id: "host-home",
            name: "Home PC",
            description: copy.homePcDesc,
            protocol: .native,
            hostname: "192.0.2.42",
            port: 4685,
            pinnedCertSha256: String(repeating: "c", count: 64),
            transportMode: .auto,
            macAddress: "02:00:5E:10:00:42",
            enableAudio: true,
            enableMobileAbr: true,
            tags: ["home"]
        )
        let companionMeta = SavedCompanionMetadata(
            id: "comp-workstation",
            name: "Studio Workstation",
            host: "192.0.2.10",
            port: 4688,
            pinnedCertSha256: certFp,
            deviceLabel: "iPhone"
        )

        let keychain = ScreenshotKeychainStore()
        try? keychain.saveSecrets(SavedHostSecrets(passwordOrToken: "VXD-DEMO-SHOWCASE-0001"), forHostId: workstation.id)
        try? keychain.saveCompanionSecrets(SavedCompanionSecrets(deviceToken: "VXDC-DEMO-SHOWCASE-0001"), forCompanionId: companionMeta.id)

        let catalogDoc = MobileCatalogDocument(
            schemaVersion: 2,
            hosts: [workstation, buildServer, homePc],
            companions: [companionMeta],
            uiLanguageBcp47: config.localeBcp47,
            vaultBiometricLockEnabled: false,
            vaultIdleTimeoutSeconds: 300,
            disconnectOnVaultLock: false,
            autoSyncClipboard: false
        )

        let vaultCoord = VaultCoordinator(
            keychain: keychain,
            biometricAuth: ScreenshotBiometricAuth(),
            coreBridge: bridge
        )
        let mcStore = MissionControlStore(
            catalogStorage: ScreenshotCatalogStorage(initial: catalogDoc),
            coreBridge: bridge,
            vault: vaultCoord
        )
        let locStore = LocalizationStore(
            coreBridge: bridge,
            initialSavedLanguage: config.localeBcp47,
            detectedOsLocaleProvider: { config.localeBcp47 }
        )
        let kmStore = KeymapProfileStore(storage: ScreenshotKeymapStorage(), coreBridge: bridge)
        let compStore = CompanionStore(
            coreBridge: bridge,
            vault: vaultCoord,
            initialCompanions: [companionMeta]
        )

        let tempInboxDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("versyx-showcase-inbox", isDirectory: true)
        self.coreBridge = bridge
        self.shareInbox = ShareInboxService(baseInboxDirectoryProvider: { tempInboxDir })
        self.demoSessionSpec = HostConnectionSpec(
            host: workstation,
            secrets: SavedHostSecrets(passwordOrToken: "VXD-DEMO-SHOWCASE-0001"),
            clientName: "VersyxDesk iOS",
            hardwareVideoH264: true,
            hardwareVideoHevc: true,
            autoReconnect: false,
            enableTouchInput: true,
            enableGamepad: true
        )
        self.demoPairingDraft = ParsedHostPairing(
            host: "192.0.2.10",
            port: 4685,
            name: "Studio Workstation",
            token: "VXD-DEMO-PAIR-0001",
            fingerprintSha256: certFp,
            role: .owner,
            expiresAtUnix: Int64(Date().timeIntervalSince1970) + 900
        )
        self.demoTransfers = [
            ActiveTransferItem(
                id: 1,
                filename: "release-notes-v0.3.pdf",
                isUpload: true,
                bytesTransferred: 4_280_000,
                totalBytes: 4_280_000,
                completed: true,
                sha256Hex: String(repeating: "f", count: 64)
            ),
            ActiveTransferItem(
                id: 2,
                filename: "design-assets.zip",
                isUpload: true,
                bytesTransferred: 184_000_000,
                totalBytes: 270_000_000,
                completed: false
            )
        ]

        _vault = StateObject(wrappedValue: vaultCoord)
        _store = StateObject(wrappedValue: mcStore)
        _l10n = StateObject(wrappedValue: locStore)
        _keymapStore = StateObject(wrappedValue: kmStore)
        _companionStore = StateObject(wrappedValue: compStore)
        _activeScreen = State(initialValue: config.initialScreen)
    }

    var body: some View {
        ZStack {
            switch activeScreen {
            case .liveDesktop, .sessionControls, .fileTransfers:
                RemoteSessionView(
                    spec: demoSessionSpec,
                    coreBridge: coreBridge,
                    keymapStore: keymapStore,
                    shareInbox: shareInbox,
                    keyDeck: store.effectiveKeyDeck,
                    initialTouchMode: .trackpad,
                    naturalScrolling: true,
                    autoSyncClipboard: false,
                    controllerFallbackToKeymap: true,
                    pendingShareBatchId: $dummyPendingShareBatchId,
                    showcaseControlsDetent: .large,
                    onShowcaseViewModelReady: { vm in
                        configureSessionViewModel(vm, for: activeScreen)
                    },
                    onDismiss: {}
                )
                .id(activeSessionLaunchId)

            case .missionControl, .copilotLive, .copilotThread, .addPcPairing, .securityVault:
                TabView(selection: $selectedTab) {
                    MissionControlView(
                        store: store,
                        coreBridge: coreBridge,
                        activeSession: .constant(nil),
                        shareInbox: shareInbox,
                        onOpenQRScanner: {}
                    )
                    .tabItem {
                        Label(l10n.tr(.navMissionControl, fallback: "Targets"), systemImage: "desktopcomputer")
                    }
                    .tag(ShowcaseRootTab.targets)

                    CompanionHomeView(
                        companionStore: companionStore,
                        missionStore: store,
                        coreBridge: coreBridge,
                        onScanQR: {}
                    )
                    .tabItem {
                        Label(l10n.tr(.navCompanion, fallback: "AI Co-Pilot"), systemImage: "sparkles")
                    }
                    .badge(companionStore.pendingApprovalCount)
                    .tag(ShowcaseRootTab.companion)
                }
                .sheet(item: $activeShowcaseSheet) { sheet in
                    switch sheet {
                    case .copilotThread:
                        CompanionThreadView(companionStore: companionStore, threadId: "thread-health")
                            .environmentObject(vault)
                            .environmentObject(l10n)
                            .environment(\.locale, l10n.swiftUILocale)
                    case .addPcPairing:
                        HostEditorSheet(
                            store: store,
                            coreBridge: coreBridge,
                            editingHost: nil,
                            pairingDraft: demoPairingDraft
                        )
                        .environmentObject(l10n)
                        .environment(\.locale, l10n.swiftUILocale)
                    case .securityVault:
                        SecurityVaultSheet(store: store, vault: vault)
                            .environmentObject(l10n)
                            .environment(\.locale, l10n.swiftUILocale)
                    }
                }
            }
        }
        .environmentObject(l10n)
        .environmentObject(vault)
        .environment(\.locale, l10n.swiftUILocale)
        .preferredColorScheme(.dark)
        .task {
            await bootstrapAndRunCommandLoop()
        }
    }

    private func configureSessionViewModel(_ vm: SessionViewModel, for screen: ScreenshotScreenId) {
        sessionVmBox.value = vm
        Task { @MainActor in
            for _ in 0..<40 {
                if vm.state.isConnected { break }
                try? await Task.sleep(nanoseconds: 50_000_000)
            }
            try? await Task.sleep(nanoseconds: 80_000_000)
            applySessionStateImmediately(vm, for: screen)
        }
    }

    @MainActor
    private func applySessionStateImmediately(_ vm: SessionViewModel, for screen: ScreenshotScreenId) {
        switch screen {
        case .liveDesktop:
            vm.requestKeyframe()
            vm.applyScreenshotShowcaseState(
                expandedTelemetry: true,
                keyboardBar: .shortcuts,
                activeSheet: nil,
                transfers: []
            )
        case .sessionControls:
            vm.applyScreenshotShowcaseState(
                expandedTelemetry: false,
                keyboardBar: nil,
                activeSheet: .controls,
                transfers: []
            )
        case .fileTransfers:
            vm.applyScreenshotShowcaseState(
                expandedTelemetry: false,
                keyboardBar: nil,
                activeSheet: .fileTransfers,
                transfers: demoTransfers
            )
        default:
            break
        }
    }

    @MainActor
    private func bootstrapAndRunCommandLoop() async {
        // Seed Vault (biometric enabled, unlocked), Mission Control reachability, and Companion state
        l10n.applyLanguageSelection(config.localeBcp47)
        try? await vault.setBiometricLockEnabled(true)
        vault.setIdleTimeoutSeconds(300)
        vault.setDisconnectOnLock(false)

        await store.refreshReachability()
        await companionStore.connect()
        await companionStore.loadThread(threadId: "thread-health")
        _ = await companionStore.loadSnapshot(sessionId: "sess-workstation", maxWidth: 1280)

        await transitionTo(screen: config.initialScreen, isInitialLaunch: true)
        writeReady(screen: config.initialScreen, seq: 0)

        let cmdUrl = FileManager.default.temporaryDirectory
            .appendingPathComponent("versyx-screenshot-cmd.json")
        var lastSeq = 0

        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 60_000_000)
            guard let data = try? Data(contentsOf: cmdUrl),
                  let cmd = try? JSONDecoder().decode(ScreenshotCommandPayload.self, from: data),
                  cmd.seq > lastSeq,
                  let next = ScreenshotScreenId(rawValue: cmd.screen)
            else {
                continue
            }
            lastSeq = cmd.seq
            await transitionTo(screen: next, isInitialLaunch: false)
            writeReady(screen: next, seq: cmd.seq)
        }
    }

    @MainActor
    private func hasAnyPresentedViewController() -> Bool {
        for scene in UIApplication.shared.connectedScenes {
            guard let winScene = scene as? UIWindowScene else { continue }
            for window in winScene.windows where window.isKeyWindow || !window.isHidden {
                if window.rootViewController?.presentedViewController != nil {
                    return true
                }
            }
        }
        return false
    }

    @MainActor
    private func waitUntilNoPresentedViewController(timeoutMs: Int = 2000) async {
        let polls = max(1, timeoutMs / 40)
        for _ in 0..<polls {
            if !hasAnyPresentedViewController() {
                break
            }
            try? await Task.sleep(nanoseconds: 40_000_000)
        }
        // Short settle pause after UIKit dismissal completion so next presentation never collides.
        try? await Task.sleep(nanoseconds: 150_000_000)
    }

    @MainActor
    private func transitionTo(screen: ScreenshotScreenId, isInitialLaunch: Bool) async {
        // Explicitly dismiss any open modal sheet (both TabView sheets and RemoteSessionView sheets)
        // and wait until UIKit reports zero presentedViewControllers before swapping views or presenting next.
        if !isInitialLaunch {
            var dismissedAnyModal = false
            if activeShowcaseSheet != nil {
                activeShowcaseSheet = nil
                dismissedAnyModal = true
            }
            if let vm = sessionVmBox.value, vm.activeSheet != nil {
                vm.activeSheet = nil
                dismissedAnyModal = true
            }
            if dismissedAnyModal || hasAnyPresentedViewController() {
                await waitUntilNoPresentedViewController()
            }
        }

        let wasSessionView = (activeScreen == .liveDesktop || activeScreen == .sessionControls || activeScreen == .fileTransfers)
        let targetIsTabSheet = (screen == .copilotThread || screen == .addPcPairing || screen == .securityVault)
        if wasSessionView && targetIsTabSheet {
            // Mount TabView first so UIKit has an active presenting controller before `.sheet(item:)` fires.
            selectedTab = (screen == .copilotThread) ? .companion : .targets
            activeScreen = (screen == .copilotThread) ? .copilotLive : .missionControl
            try? await Task.sleep(nanoseconds: 250_000_000)
        }

        switch screen {
        case .liveDesktop, .sessionControls, .fileTransfers:
            if wasSessionView, let existingVm = sessionVmBox.value {
                // Reuse the live Metal session across 01_live_desktop -> 05_session_controls -> 07_file_transfers
                // without tearing down and rebuilding MTKView/Metal pipelines 3x per locale.
                activeScreen = screen
                applySessionStateImmediately(existingVm, for: screen)
            } else {
                if !(isInitialLaunch && activeScreen == screen) {
                    activeSessionLaunchId = UUID()
                }
                activeScreen = screen
            }
            // Allow Metal frame upload + sheet presentation animation + layout settle
            try? await Task.sleep(nanoseconds: 850_000_000)

        case .missionControl:
            selectedTab = .targets
            activeScreen = .missionControl
            try? await Task.sleep(nanoseconds: 500_000_000)

        case .copilotLive:
            selectedTab = .companion
            activeScreen = .copilotLive
            _ = await companionStore.loadSnapshot(sessionId: "sess-workstation", maxWidth: 1280)
            try? await Task.sleep(nanoseconds: 600_000_000)

        case .copilotThread:
            selectedTab = .companion
            await companionStore.loadThread(threadId: "thread-health")
            activeScreen = .copilotThread
            activeShowcaseSheet = .copilotThread
            try? await Task.sleep(nanoseconds: 800_000_000)

        case .addPcPairing:
            selectedTab = .targets
            activeScreen = .addPcPairing
            activeShowcaseSheet = .addPcPairing
            try? await Task.sleep(nanoseconds: 800_000_000)

        case .securityVault:
            selectedTab = .targets
            activeScreen = .securityVault
            activeShowcaseSheet = .securityVault
            try? await Task.sleep(nanoseconds: 800_000_000)
        }
    }

    private func writeReady(screen: ScreenshotScreenId, seq: Int) {
        let readyUrl = FileManager.default.temporaryDirectory
            .appendingPathComponent("versyx-screenshot-ready.json")
        let payload = ScreenshotReadyPayload(screen: screen.rawValue, locale: config.localeBcp47, seq: seq)
        if let data = try? JSONEncoder().encode(payload) {
            try? data.write(to: readyUrl, options: .atomic)
        }
    }
}
#endif
