import Foundation
import VersyxDeskLogic

/// Live `TerminalEmulatorDriverProtocol` wrapping UniFFI `MobileTerminalEmulator`.
final class UniFfiTerminalDriver: TerminalEmulatorDriverProtocol, @unchecked Sendable {
    private let emulator: MobileTerminalEmulator

    init(cols: UInt16, rows: UInt16) {
        self.emulator = MobileTerminalEmulator(cols: cols, rows: rows)
    }

    func feedBytes(_ bytes: Data) {
        emulator.feedBytes(bytes: bytes)
    }

    func resize(cols: UInt16, rows: UInt16) {
        emulator.resize(cols: cols, rows: rows)
    }

    func clearAll() {
        emulator.clearAll()
    }

    func snapshot(scrollOffsetFromBottom: UInt32) -> TerminalSnapshotModel {
        let snap = emulator.snapshot(scrollOffsetFromBottom: scrollOffsetFromBottom)
        let rows = snap.visibleRows.map { row in
            TerminalRowModel(
                text: row.text,
                runs: row.runs.map { run in
                    TerminalStyleRunModel(
                        startByte: run.startByte,
                        endByte: run.endByte,
                        fgRgb: run.fgRgb,
                        bgRgb: run.bgRgb,
                        bold: run.bold,
                        dim: run.dim,
                        italic: run.italic,
                        underline: run.underline
                    )
                }
            )
        }
        return TerminalSnapshotModel(
            cols: snap.cols,
            rows: snap.rows,
            title: snap.title,
            cursorVisible: snap.cursorVisible,
            cursorRow: snap.cursorRow,
            cursorCol: snap.cursorCol,
            altScreenActive: snap.altScreenActive,
            scrollbackLen: snap.scrollbackLen,
            totalLines: snap.totalLines,
            visibleRows: rows
        )
    }

    func extractPlainText(maxLines: UInt32) -> String {
        emulator.extractPlainText(maxLines: maxLines)
    }
}
