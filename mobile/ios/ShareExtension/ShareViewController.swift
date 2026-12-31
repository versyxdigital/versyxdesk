import Foundation
import UIKit
import UniformTypeIdentifiers

/// Lightweight iOS Share Sheet extension with ZERO Rust/XCFramework linkage (stays well under the
/// 120 MiB iOS extension memory ceiling). Streams shared files and images via file representation
/// into the App Group inbox (`group.digital.versyx.versyxdesk/ShareInbox/<batchId>/manifest.json`)
/// with `completeFileProtectionUntilFirstUserAuthentication` so the host VersyxDesk app discovers
/// and streams them via chunked transfer on launch or foreground return.
final class ShareViewController: UIViewController {
    private static let appGroupId = "group.digital.versyx.versyxdesk"
    private static let maxBatchFiles = 16
    private static let maxSingleFileBytes: UInt64 = 2 * 1024 * 1024 * 1024 // 2 GiB

    /// Exact shared JSON schema mirrored verbatim by `ShareInboxService.StagedItem`.
    private struct StagedItem: Codable {
        let originalName: String
        let storedName: String
        let byteCount: UInt64
    }

    /// Exact shared JSON schema mirrored verbatim by `ShareInboxService.StagedBatchManifest`.
    private struct StagedBatchManifest: Codable {
        let batchId: String
        let createdAtUnix: Int64
        let items: [StagedItem]
    }

    private let statusLabel = UILabel()
    private let spinner = UIActivityIndicatorView(style: .medium)

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.024, green: 0.024, blue: 0.024, alpha: 1.0)
        setupUi()
        stageSharedItems()
    }

    private func setupUi() {
        spinner.color = .white
        spinner.startAnimating()
        spinner.translatesAutoresizingMaskIntoConstraints = false

        statusLabel.text = ShareL10n.staging()
        statusLabel.textColor = UIColor(white: 0.92, alpha: 1.0)
        statusLabel.font = .preferredFont(forTextStyle: .subheadline)
        statusLabel.textAlignment = .center
        statusLabel.numberOfLines = 3
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        view.addSubview(spinner)
        view.addSubview(statusLabel)

        NSLayoutConstraint.activate([
            spinner.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            spinner.centerYAnchor.constraint(equalTo: view.centerYAnchor, constant: -18),
            statusLabel.topAnchor.constraint(equalTo: spinner.bottomAnchor, constant: 12),
            statusLabel.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 24),
            statusLabel.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -24)
        ])
    }

    private func stageSharedItems() {
        guard let containerURL = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: Self.appGroupId
        ) else {
            finishWithError(ShareL10n.containerUnavailable())
            return
        }

        let batchId = UUID().uuidString.lowercased()
        let inboxRoot = containerURL
            .appendingPathComponent("ShareInbox", isDirectory: true)
            .appendingPathComponent(batchId, isDirectory: true)

        do {
            try FileManager.default.createDirectory(at: inboxRoot, withIntermediateDirectories: true)
        } catch {
            finishWithError(ShareL10n.createDirFailed())
            return
        }

        let providers = collectAttachments().prefix(Self.maxBatchFiles)
        guard !providers.isEmpty else {
            finishWithError(ShareL10n.noSupportedFiles())
            return
        }

        let group = DispatchGroup()
        let lock = NSLock()
        var stagedItems: [StagedItem] = []

        for (index, provider) in providers.enumerated() {
            let typeId: String?
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                typeId = UTType.fileURL.identifier
            } else if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
                typeId = UTType.image.identifier
            } else if provider.hasItemConformingToTypeIdentifier(UTType.movie.identifier) {
                typeId = UTType.movie.identifier
            } else if provider.hasItemConformingToTypeIdentifier(UTType.data.identifier) {
                typeId = UTType.data.identifier
            } else {
                typeId = nil
            }

            guard let resolvedTypeId = typeId else { continue }
            group.enter()
            if resolvedTypeId == UTType.fileURL.identifier {
                provider.loadItem(forTypeIdentifier: resolvedTypeId, options: nil) { item, _ in
                    defer { group.leave() }
                    guard let url = item as? URL else { return }
                    let accessed = url.startAccessingSecurityScopedResource()
                    defer { if accessed { url.stopAccessingSecurityScopedResource() } }
                    if let staged = Self.copyFileToBatch(srcURL: url, batchDir: inboxRoot, index: index, fallbackName: nil) {
                        lock.lock()
                        stagedItems.append(staged)
                        lock.unlock()
                    }
                }
            } else {
                // Stream images/movies/data via loadFileRepresentation so large assets never spike extension RAM.
                provider.loadFileRepresentation(forTypeIdentifier: resolvedTypeId) { tempURL, _ in
                    defer { group.leave() }
                    guard let tempURL else { return }
                    let fallback = resolvedTypeId == UTType.image.identifier
                        ? "shared-image-\(index + 1).png"
                        : "shared-file-\(index + 1).bin"
                    if let staged = Self.copyFileToBatch(srcURL: tempURL, batchDir: inboxRoot, index: index, fallbackName: fallback) {
                        lock.lock()
                        stagedItems.append(staged)
                        lock.unlock()
                    }
                }
            }
        }

        group.notify(queue: .main) { [weak self] in
            guard let self else { return }
            guard !stagedItems.isEmpty else {
                try? FileManager.default.removeItem(at: inboxRoot)
                self.finishWithError(ShareL10n.noReadableFiles())
                return
            }

            let manifest = StagedBatchManifest(
                batchId: batchId,
                createdAtUnix: Int64(Date().timeIntervalSince1970),
                items: stagedItems
            )
            let manifestURL = inboxRoot.appendingPathComponent("manifest.json")
            do {
                let encoded = try JSONEncoder().encode(manifest)
                try encoded.write(to: manifestURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            } catch {
                try? FileManager.default.removeItem(at: inboxRoot)
                self.finishWithError(ShareL10n.writeManifestFailed())
                return
            }

            self.spinner.stopAnimating()
            self.statusLabel.text = ShareL10n.stagedReady(count: stagedItems.count)
            if let handoffURL = URL(string: "versyxdesk://share-upload?batch=\(batchId)") {
                self.extensionContext?.open(handoffURL) { _ in
                    self.extensionContext?.completeRequest(returningItems: nil)
                }
            } else {
                self.extensionContext?.completeRequest(returningItems: nil)
            }
        }
    }

    private func collectAttachments() -> [NSItemProvider] {
        guard let items = extensionContext?.inputItems as? [NSExtensionItem] else { return [] }
        return items.compactMap(\.attachments).flatMap { $0 }
    }

    private static func copyFileToBatch(srcURL: URL, batchDir: URL, index: Int, fallbackName: String?) -> StagedItem? {
        let fm = FileManager.default
        guard let attrs = try? fm.attributesOfItem(atPath: srcURL.path) else { return nil }
        if let fileType = attrs[.type] as? FileAttributeType, fileType != .typeRegular {
            return nil
        }
        let rawSize = (attrs[.size] as? NSNumber)?.int64Value ?? -1
        guard rawSize >= 0 else { return nil }
        let byteCount = UInt64(rawSize)
        guard byteCount <= maxSingleFileBytes else { return nil }

        let candidateName = srcURL.lastPathComponent.isEmpty ? (fallbackName ?? "") : srcURL.lastPathComponent
        let safeOriginal = sanitizeFilename(candidateName, fallbackIndex: index)
        let storedName = String(format: "%02d_%@", index, safeOriginal)
        let destURL = batchDir.appendingPathComponent(storedName)
        do {
            try fm.copyItem(at: srcURL, to: destURL)
            try? fm.setAttributes(
                [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication],
                ofItemAtPath: destURL.path
            )
            return StagedItem(originalName: safeOriginal, storedName: storedName, byteCount: byteCount)
        } catch {
            return nil
        }
    }

    private static func sanitizeFilename(_ raw: String, fallbackIndex: Int) -> String {
        let stripped = raw
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "\\", with: "_")
            .replacingOccurrences(of: "..", with: "_")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return stripped.isEmpty ? "file-\(fallbackIndex + 1).bin" : String(stripped.prefix(128))
    }

    private func finishWithError(_ message: String) {
        spinner.stopAnimating()
        statusLabel.text = message
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { [weak self] in
            self?.extensionContext?.cancelRequest(
                withError: NSError(
                    domain: "digital.versyx.versyxdesk.share",
                    code: 1,
                    userInfo: [NSLocalizedDescriptionKey: message]
                )
            )
        }
    }
}

/// Zero-dependency 12-locale lookup for the lightweight Share Extension (keeps extension memory
/// well below iOS's 120 MiB ceiling without linking the Rust XCFramework).
private enum ShareL10n {
    private static var lang: String {
        let tag = (Locale.preferredLanguages.first ?? "en").lowercased()
        if tag.hasPrefix("zh") { return "zh" }
        if tag.hasPrefix("pt") { return "pt" }
        return String(tag.prefix(2))
    }

    static func staging() -> String {
        switch lang {
        case "es": return "Preparando archivos para VersyxDesk…"
        case "fr": return "Préparation des fichiers pour VersyxDesk…"
        case "it": return "Preparazione dei file per VersyxDesk…"
        case "de": return "Dateien werden für VersyxDesk vorbereitet…"
        case "pl": return "Przygotowywanie plików dla VersyxDesk…"
        case "pt": return "Preparando arquivos para o VersyxDesk…"
        case "ru": return "Подготовка файлов для VersyxDesk…"
        case "uk": return "Підготовка файлів для VersyxDesk…"
        case "ja": return "VersyxDesk 用にファイルを準備中…"
        case "zh": return "正在为 VersyxDesk 准备文件…"
        case "ko": return "VersyxDesk용 파일 준비 중…"
        default: return "Preparing files for VersyxDesk…"
        }
    }

    static func containerUnavailable() -> String {
        switch lang {
        case "es": return "El almacenamiento compartido no está disponible."
        case "fr": return "Le stockage partagé est indisponible."
        case "it": return "Archiviazione condivisa non disponibile."
        case "de": return "Gemeinsamer Speicher ist nicht verfügbar."
        case "pl": return "Współdzielona pamięć jest niedostępna."
        case "pt": return "O armazenamento compartilhado não está disponível."
        case "ru": return "Общее хранилище недоступно."
        case "uk": return "Спільне сховище недоступне."
        case "ja": return "共有ストレージを利用できません。"
        case "zh": return "共享存储不可用。"
        case "ko": return "공유 저장소를 사용할 수 없습니다."
        default: return "Shared storage is unavailable."
        }
    }

    static func createDirFailed() -> String {
        switch lang {
        case "es": return "No se pudo preparar la carpeta para los archivos."
        case "fr": return "Impossible de préparer le dossier de transfert."
        case "it": return "Impossibile preparare la cartella per i file."
        case "de": return "Ordner für Dateien konnte nicht erstellt werden."
        case "pl": return "Nie udało się przygotować folderu na pliki."
        case "pt": return "Não foi possível preparar a pasta de arquivos."
        case "ru": return "Не удалось создать папку для файлов."
        case "uk": return "Не вдалося створити папку для файлів."
        case "ja": return "ファイル用のフォルダーを作成できませんでした。"
        case "zh": return "无法创建文件暂存目录。"
        case "ko": return "파일 준비 폴더를 만들 수 없습니다."
        default: return "Could not prepare folder for files."
        }
    }

    static func noSupportedFiles() -> String {
        switch lang {
        case "es": return "No se seleccionaron archivos ni imágenes compatibles."
        case "fr": return "Aucun fichier ni image compatible sélectionné."
        case "it": return "Nessun file o immagine supportata selezionata."
        case "de": return "Keine unterstützten Dateien oder Bilder ausgewählt."
        case "pl": return "Nie wybrano obsługiwanych plików ani obrazów."
        case "pt": return "Nenhum arquivo ou imagem compatível selecionado."
        case "ru": return "Поддерживаемые файлы или изображения не выбраны."
        case "uk": return "Підтримувані файли або зображення не вибрано."
        case "ja": return "対応しているファイルまたは画像が選択されていません。"
        case "zh": return "未选择受支持的文件或图片。"
        case "ko": return "지원되는 파일이나 이미지가 선택되지 않았습니다."
        default: return "No supported files or images selected."
        }
    }

    static func noReadableFiles() -> String {
        switch lang {
        case "es": return "No se pudieron preparar los archivos seleccionados."
        case "fr": return "Aucun fichier lisible n’a pu être préparé."
        case "it": return "Impossibile preparare i file selezionati."
        case "de": return "Keine lesbaren Dateien konnten vorbereitet werden."
        case "pl": return "Nie udało się przygotować żadnego pliku."
        case "pt": return "Não foi possível preparar os arquivos selecionados."
        case "ru": return "Не удалось подготовить ни одного файла."
        case "uk": return "Не вдалося підготувати жодного файлу."
        case "ja": return "読み取り可能なファイルを準備できませんでした。"
        case "zh": return "无法准备任何可读文件。"
        case "ko": return "읽을 수 있는 파일을 준비하지 못했습니다."
        default: return "No readable files could be prepared."
        }
    }

    static func writeManifestFailed() -> String {
        switch lang {
        case "es": return "No se pudo guardar la lista de archivos compartidos."
        case "fr": return "Impossible d’enregistrer la liste des fichiers partagés."
        case "it": return "Impossibile salvare l'elenco dei file condivisi."
        case "de": return "Liste der geteilten Dateien konnte nicht gespeichert werden."
        case "pl": return "Nie udało się zapisać listy udostępnionych plików."
        case "pt": return "Não foi possível salvar a lista de arquivos compartilhados."
        case "ru": return "Не удалось сохранить список общих файлов."
        case "uk": return "Не вдалося зберегти список спільних файлів."
        case "ja": return "共有ファイルの一覧を保存できませんでした。"
        case "zh": return "无法保存共享文件清单。"
        case "ko": return "공유 파일 목록을 저장할 수 없습니다."
        default: return "Could not save shared file list."
        }
    }

    static func stagedReady(count: Int) -> String {
        switch lang {
        case "es": return "Listo (\(count)). Abre VersyxDesk para subirlo."
        case "fr": return "Prêt (\(count)). Ouvrez VersyxDesk pour envoyer."
        case "it": return "Pronto (\(count)). Apri VersyxDesk per caricare."
        case "de": return "Bereit (\(count)). VersyxDesk zum Hochladen öffnen."
        case "pl": return "Gotowe (\(count)). Otwórz VersyxDesk, aby przesłać."
        case "pt": return "Pronto (\(count)). Abra o VersyxDesk para enviar."
        case "ru": return "Готово (\(count)). Откройте VersyxDesk для отправки."
        case "uk": return "Готово (\(count)). Відкрийте VersyxDesk для надсилання."
        case "ja": return "準備完了（\(count) 件）。VersyxDesk を開いてアップロードしてください。"
        case "zh": return "已就绪（\(count) 项）。打开 VersyxDesk 即可上传。"
        case "ko": return "준비 완료(\(count)개). VersyxDesk를 열어 업로드하세요."
        default: return "Ready (\(count)). Open VersyxDesk to upload."
        }
    }
}
