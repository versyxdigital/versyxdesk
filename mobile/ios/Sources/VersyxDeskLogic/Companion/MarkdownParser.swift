import Foundation

/// Column alignment parsed from a GitHub-Flavored Markdown table delimiter row.
public enum MarkdownTableAlignment: Equatable, Sendable {
    case leading
    case center
    case trailing
}

/// Block-level AST produced by `MarkdownParser` for rich AI Co-Pilot message rendering.
public enum MarkdownBlock: Equatable, Sendable {
    case heading(level: Int, text: String)
    case paragraph(text: String)
    case codeBlock(language: String?, code: String)
    case table(headers: [String], alignments: [MarkdownTableAlignment], rows: [[String]])
    case bulletList(items: [String])
    case orderedList(start: Int, items: [String])
    case blockquote(text: String)
    case thematicBreak
}

/// Zero-dependency, linear-time GitHub-Flavored Markdown block parser covering headings,
/// GFM pipe tables (with column alignment, escaped pipes `\|`, and inline backticks),
/// fenced code blocks (`` ``` `` / `~~~`), bullet & ordered lists, blockquotes, horizontal
/// rules, and paragraphs. Inline formatting (`**bold**`, `*italic*`, `` `code` ``, links)
/// is preserved verbatim inside block text for native SwiftUI `AttributedString` rendering.
public enum MarkdownParser {
    public static func parse(_ raw: String) -> [MarkdownBlock] {
        let normalized = raw
            .replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
        let lines = normalized.components(separatedBy: "\n")
        var blocks: [MarkdownBlock] = []
        var idx = 0

        while idx < lines.count {
            let line = lines[idx]
            let trimmed = line.trimmingCharacters(in: .whitespaces)

            if trimmed.isEmpty {
                idx += 1
                continue
            }

            // 1. Fenced code block (``` or ~~~)
            if let fence = parseCodeFenceOpen(trimmed) {
                idx += 1
                var codeLines: [String] = []
                while idx < lines.count {
                    let candidate = lines[idx]
                    if isCodeFenceClose(candidate.trimmingCharacters(in: .whitespaces), char: fence.char, minCount: fence.count) {
                        idx += 1
                        break
                    }
                    codeLines.append(candidate)
                    idx += 1
                }
                blocks.append(.codeBlock(language: fence.language, code: codeLines.joined(separator: "\n")))
                continue
            }

            // 2. ATX Heading (# .. ######)
            if let heading = parseHeading(trimmed) {
                blocks.append(.heading(level: heading.level, text: heading.text))
                idx += 1
                continue
            }

            // 3. Thematic break (---, ***, ___)
            if isThematicBreak(trimmed) {
                blocks.append(.thematicBreak)
                idx += 1
                continue
            }

            // 4. GFM Pipe Table (header row + delimiter row + 0..N body rows)
            if idx + 1 < lines.count,
               line.contains("|"),
               let alignments = parseTableDelimiterRow(lines[idx + 1]) {
                let rawHeaders = splitTableRow(line)
                if !rawHeaders.isEmpty && rawHeaders.count == alignments.count {
                    let colCount = rawHeaders.count
                    idx += 2
                    var rows: [[String]] = []
                    while idx < lines.count {
                        let rowLine = lines[idx]
                        let rowTrimmed = rowLine.trimmingCharacters(in: .whitespaces)
                        if rowTrimmed.isEmpty || !rowLine.contains("|") {
                            break
                        }
                        if isBlockStartBreakingTable(rowTrimmed) {
                            break
                        }
                        var cells = splitTableRow(rowLine)
                        if cells.count < colCount {
                            cells.append(contentsOf: Array(repeating: "", count: colCount - cells.count))
                        } else if cells.count > colCount {
                            cells = Array(cells.prefix(colCount))
                        }
                        rows.append(cells)
                        idx += 1
                    }
                    blocks.append(.table(headers: rawHeaders, alignments: alignments, rows: rows))
                    continue
                }
            }

            // 5. Blockquote (> ...)
            if trimmed.hasPrefix(">") {
                var quoteLines: [String] = []
                while idx < lines.count {
                    let qTrim = lines[idx].trimmingCharacters(in: .whitespaces)
                    guard qTrim.hasPrefix(">") else { break }
                    var stripped = String(qTrim.dropFirst())
                    if stripped.hasPrefix(" ") {
                        stripped = String(stripped.dropFirst())
                    }
                    quoteLines.append(stripped)
                    idx += 1
                }
                blocks.append(.blockquote(text: quoteLines.joined(separator: "\n")))
                continue
            }

            // 6. Bullet list (-, *, +)
            if let firstItem = parseBulletItem(line) {
                var items: [String] = [firstItem]
                idx += 1
                while idx < lines.count {
                    let cur = lines[idx]
                    let curTrim = cur.trimmingCharacters(in: .whitespaces)
                    if curTrim.isEmpty {
                        break
                    }
                    if let nextItem = parseBulletItem(cur) {
                        items.append(nextItem)
                        idx += 1
                    } else if cur.hasPrefix("  ") || cur.hasPrefix("\t"),
                              !isBlockStarter(lines: lines, index: idx) {
                        items[items.count - 1] += " " + curTrim
                        idx += 1
                    } else {
                        break
                    }
                }
                blocks.append(.bulletList(items: items))
                continue
            }

            // 7. Ordered list (1. / 1))
            if let firstOrd = parseOrderedItem(line) {
                let startNumber = firstOrd.number
                var items: [String] = [firstOrd.text]
                idx += 1
                while idx < lines.count {
                    let cur = lines[idx]
                    let curTrim = cur.trimmingCharacters(in: .whitespaces)
                    if curTrim.isEmpty {
                        break
                    }
                    if let nextOrd = parseOrderedItem(cur) {
                        items.append(nextOrd.text)
                        idx += 1
                    } else if cur.hasPrefix("  ") || cur.hasPrefix("\t"),
                              !isBlockStarter(lines: lines, index: idx) {
                        items[items.count - 1] += " " + curTrim
                        idx += 1
                    } else {
                        break
                    }
                }
                blocks.append(.orderedList(start: startNumber, items: items))
                continue
            }

            // 8. Paragraph — consume contiguous non-block lines
            var paraLines: [String] = [trimmed]
            idx += 1
            while idx < lines.count {
                let nextTrim = lines[idx].trimmingCharacters(in: .whitespaces)
                if nextTrim.isEmpty || isBlockStarter(lines: lines, index: idx) {
                    break
                }
                paraLines.append(nextTrim)
                idx += 1
            }
            blocks.append(.paragraph(text: paraLines.joined(separator: "\n")))
        }

        return blocks
    }

    // MARK: - Block Detectors

    private static func isBlockStarter(lines: [String], index: Int) -> Bool {
        let line = lines[index]
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { return true }
        if parseCodeFenceOpen(trimmed) != nil { return true }
        if parseHeading(trimmed) != nil { return true }
        if isThematicBreak(trimmed) { return true }
        if trimmed.hasPrefix(">") { return true }
        if parseBulletItem(line) != nil { return true }
        if parseOrderedItem(line) != nil { return true }
        if index + 1 < lines.count,
           line.contains("|"),
           let alignments = parseTableDelimiterRow(lines[index + 1]),
           splitTableRow(line).count == alignments.count {
            return true
        }
        return false
    }

    private static func isBlockStartBreakingTable(_ trimmed: String) -> Bool {
        parseCodeFenceOpen(trimmed) != nil
            || parseHeading(trimmed) != nil
            || trimmed.hasPrefix(">")
    }

    private static func parseCodeFenceOpen(_ trimmed: String) -> (char: Character, count: Int, language: String?)? {
        guard let first = trimmed.first, first == "`" || first == "~" else { return nil }
        var count = 0
        for ch in trimmed {
            if ch == first { count += 1 } else { break }
        }
        guard count >= 3 else { return nil }
        let rest = String(trimmed.dropFirst(count)).trimmingCharacters(in: .whitespaces)
        // Info string for backtick fences must not contain backticks (CommonMark §4.5).
        if first == "`" && rest.contains("`") { return nil }
        let langToken = rest.split(whereSeparator: { $0.isWhitespace }).first.map(String.init)
        let language = (langToken?.isEmpty == false) ? langToken : nil
        return (first, count, language)
    }

    private static func isCodeFenceClose(_ trimmed: String, char: Character, minCount: Int) -> Bool {
        guard trimmed.count >= minCount else { return false }
        return trimmed.allSatisfy { $0 == char }
    }

    private static func parseHeading(_ trimmed: String) -> (level: Int, text: String)? {
        guard trimmed.hasPrefix("#") else { return nil }
        var level = 0
        for ch in trimmed {
            if ch == "#" { level += 1 } else { break }
        }
        guard level >= 1 && level <= 6 else { return nil }
        let rest = trimmed.dropFirst(level)
        guard rest.isEmpty || rest.first == " " || rest.first == "\t" else { return nil }
        var title = String(rest).trimmingCharacters(in: .whitespaces)
        // Strip optional closing ATX hashes preceded by whitespace.
        while title.hasSuffix("#") {
            let withoutHash = title.dropLast()
            if withoutHash.isEmpty || withoutHash.last == " " || withoutHash.last == "\t" || withoutHash.last == "#" {
                title = String(withoutHash)
            } else {
                break
            }
        }
        title = title.trimmingCharacters(in: .whitespaces)
        guard !title.isEmpty else { return nil }
        return (level, title)
    }

    private static func isThematicBreak(_ trimmed: String) -> Bool {
        let compact = trimmed.filter { $0 != " " && $0 != "\t" }
        guard compact.count >= 3, let first = compact.first else { return false }
        guard first == "-" || first == "*" || first == "_" else { return false }
        return compact.allSatisfy { $0 == first }
    }

    private static func parseBulletItem(_ line: String) -> String? {
        var leadingSpaces = 0
        var idx = line.startIndex
        while idx < line.endIndex && line[idx] == " " && leadingSpaces < 3 {
            leadingSpaces += 1
            idx = line.index(after: idx)
        }
        guard idx < line.endIndex else { return nil }
        let marker = line[idx]
        guard marker == "-" || marker == "*" || marker == "+" else { return nil }
        let afterMarker = line.index(after: idx)
        guard afterMarker < line.endIndex, line[afterMarker] == " " || line[afterMarker] == "\t" else {
            return nil
        }
        let body = String(line[line.index(after: afterMarker)...]).trimmingCharacters(in: .whitespaces)
        return body.isEmpty ? nil : body
    }

    private static func parseOrderedItem(_ line: String) -> (number: Int, text: String)? {
        var leadingSpaces = 0
        var idx = line.startIndex
        while idx < line.endIndex && line[idx] == " " && leadingSpaces < 3 {
            leadingSpaces += 1
            idx = line.index(after: idx)
        }
        let numStart = idx
        var digits = 0
        while idx < line.endIndex && line[idx].isASCII && line[idx].isNumber && digits < 9 {
            digits += 1
            idx = line.index(after: idx)
        }
        guard digits > 0, idx < line.endIndex else { return nil }
        let delim = line[idx]
        guard delim == "." || delim == ")" else { return nil }
        let afterDelim = line.index(after: idx)
        guard afterDelim < line.endIndex, line[afterDelim] == " " || line[afterDelim] == "\t" else {
            return nil
        }
        guard let number = Int(line[numStart..<idx]) else { return nil }
        let body = String(line[line.index(after: afterDelim)...]).trimmingCharacters(in: .whitespaces)
        guard !body.isEmpty else { return nil }
        return (number, body)
    }

    // MARK: - GFM Table Helpers

    private static func parseTableDelimiterRow(_ line: String) -> [MarkdownTableAlignment]? {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, trimmed.contains("-") else { return nil }
        // Require at least one pipe so plain `---` thematic breaks aren't parsed as 1-col tables.
        guard trimmed.contains("|") else { return nil }
        let cells = splitTableRow(trimmed)
        guard !cells.isEmpty else { return nil }
        var alignments: [MarkdownTableAlignment] = []
        alignments.reserveCapacity(cells.count)
        for cell in cells {
            let c = cell.trimmingCharacters(in: .whitespaces)
            guard !c.isEmpty else { return nil }
            let leftColon = c.hasPrefix(":")
            let rightColon = c.hasSuffix(":")
            let coreStart = leftColon ? c.index(after: c.startIndex) : c.startIndex
            let coreEnd = rightColon && c.count > (leftColon ? 1 : 0) ? c.index(before: c.endIndex) : c.endIndex
            let core = c[coreStart..<coreEnd]
            guard !core.isEmpty, core.allSatisfy({ $0 == "-" }) else { return nil }
            if leftColon && rightColon {
                alignments.append(.center)
            } else if rightColon {
                alignments.append(.trailing)
            } else {
                alignments.append(.leading)
            }
        }
        return alignments
    }

    /// Splits a GFM table row on unescaped `|` characters outside inline backtick spans,
    /// stripping optional outer pipes and unescaping `\|` inside cells.
    private static func splitTableRow(_ line: String) -> [String] {
        var trimmed = line.trimmingCharacters(in: .whitespaces)
        if trimmed.hasPrefix("|") {
            trimmed.removeFirst()
        }
        if trimmed.hasSuffix("|") && !hasEscapedTrailingPipe(trimmed) {
            trimmed.removeLast()
        }

        var cells: [String] = []
        var current = ""
        var inBackticks = false
        var escaped = false

        for ch in trimmed {
            if escaped {
                if ch == "|" {
                    current.append("|")
                } else {
                    current.append("\\")
                    current.append(ch)
                }
                escaped = false
                continue
            }
            if ch == "\\" && !inBackticks {
                escaped = true
                continue
            }
            if ch == "`" {
                inBackticks.toggle()
                current.append(ch)
                continue
            }
            if ch == "|" && !inBackticks {
                cells.append(current.trimmingCharacters(in: .whitespaces))
                current = ""
                continue
            }
            current.append(ch)
        }
        if escaped {
            current.append("\\")
        }
        cells.append(current.trimmingCharacters(in: .whitespaces))
        return cells
    }

    /// Returns true when the trailing `|` is escaped by an odd number of preceding backslashes.
    private static func hasEscapedTrailingPipe(_ s: String) -> Bool {
        guard s.hasSuffix("|") else { return false }
        var backslashes = 0
        var idx = s.index(before: s.endIndex)
        while idx > s.startIndex {
            idx = s.index(before: idx)
            if s[idx] == "\\" {
                backslashes += 1
            } else {
                break
            }
        }
        return !backslashes.isMultiple(of: 2)
    }
}

/// Deterministic column-width calculator for `MarkdownTableBlockView` so SwiftUI table rows
/// measure wrapped multi-line cell heights at concrete widths (preventing `Grid` inside
/// `ScrollView(.horizontal)` from computing single-line row heights and overlapping text).
public enum MarkdownTableLayout {
    /// Returns concrete point widths (including horizontal cell padding) for each table column.
    public static func columnWidths(headers: [String], rows: [[String]]) -> [Double] {
        guard !headers.isEmpty else { return [] }
        let colCount = headers.count
        var maxChars = headers.map { visibleCharCount($0) }

        for row in rows {
            for colIdx in 0..<min(colCount, row.count) {
                let len = visibleCharCount(row[colIdx])
                if len > maxChars[colIdx] {
                    maxChars[colIdx] = len
                }
            }
        }

        return (0..<colCount).map { colIdx in
            let estimated = Double(maxChars[colIdx]) * 7.2 + 24.0
            if colCount == 1 {
                return min(300.0, max(120.0, estimated))
            } else if colCount == 2 {
                let cap: Double = (colIdx == 0) ? 128.0 : 215.0
                let floor: Double = (colIdx == 0) ? 84.0 : 120.0
                return min(cap, max(floor, estimated))
            } else {
                return min(185.0, max(72.0, estimated))
            }
        }
    }

    private static func visibleCharCount(_ raw: String) -> Int {
        // Ignore lightweight inline Markdown syntax tokens (`**`, `` ` ``) when estimating width.
        let stripped = raw
            .replacingOccurrences(of: "**", with: "")
            .replacingOccurrences(of: "`", with: "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return stripped.count
    }
}
