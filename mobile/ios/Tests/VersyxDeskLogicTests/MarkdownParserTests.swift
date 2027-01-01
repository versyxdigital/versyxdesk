import XCTest
@testable import VersyxDeskLogic

final class MarkdownParserTests: XCTestCase {
    func testParsesGfmTableFromSystemInfoReport() {
        let input = """
        I opened **PowerShell 7** and collected the system inventory.

        | Category | Observed |
        |---|---|
        | Operating system | Windows 11, 64-bit |
        | Memory | 32 GiB total, 16 GiB free |
        | Storage | `C:\\` 118 GiB free |
        """

        let blocks = MarkdownParser.parse(input)
        XCTAssertEqual(blocks.count, 2)
        XCTAssertEqual(
            blocks[0],
            .paragraph(text: "I opened **PowerShell 7** and collected the system inventory.")
        )
        XCTAssertEqual(
            blocks[1],
            .table(
                headers: ["Category", "Observed"],
                alignments: [.leading, .leading],
                rows: [
                    ["Operating system", "Windows 11, 64-bit"],
                    ["Memory", "32 GiB total, 16 GiB free"],
                    ["Storage", "`C:\\` 118 GiB free"],
                ]
            )
        )
    }

    func testParsesTableAlignmentsEscapedPipesAndInlineCodePipes() {
        let input = """
        | Key | Count | Command |
        | :--- | ---: | :---: |
        | A \\| B | 42 | `Get-Process | Sort-Object` |
        | Short | 7 |
        """

        let blocks = MarkdownParser.parse(input)
        XCTAssertEqual(blocks.count, 1)
        XCTAssertEqual(
            blocks[0],
            .table(
                headers: ["Key", "Count", "Command"],
                alignments: [.leading, .trailing, .center],
                rows: [
                    ["A | B", "42", "`Get-Process | Sort-Object`"],
                    ["Short", "7", ""],
                ]
            )
        )
    }

    func testParsesHeadingsListsBlockquotesCodeFencesAndRules() {
        let input = """
        ## Summary

        - First item
          continued cleanly
        - Second item

        1. Step one
        2. Step two

        > Quoted note
        > second line

        ---

        ```powershell
        Get-ComputerInfo | Select-Object OsName
        ```
        """

        let blocks = MarkdownParser.parse(input)
        XCTAssertEqual(
            blocks,
            [
                .heading(level: 2, text: "Summary"),
                .bulletList(items: ["First item continued cleanly", "Second item"]),
                .orderedList(start: 1, items: ["Step one", "Step two"]),
                .blockquote(text: "Quoted note\nsecond line"),
                .thematicBreak,
                .codeBlock(language: "powershell", code: "Get-ComputerInfo | Select-Object OsName"),
            ]
        )
    }

    func testHandlesUnclosedCodeFenceAndBlankInputGracefully() {
        XCTAssertEqual(MarkdownParser.parse("   \n\t\n"), [])

        let streaming = """
        ```json
        {"status": "running"
        """
        XCTAssertEqual(
            MarkdownParser.parse(streaming),
            [.codeBlock(language: "json", code: "{\"status\": \"running\"")]
        )
    }

    func testComputesBoundedDeterministicTableColumnWidths() {
        let twoCol = MarkdownTableLayout.columnWidths(
            headers: ["Category", "Observed"],
            rows: [
                ["PowerShell session", "user, working directory C:\\Program Files\\PowerShell\\7"],
                ["Hardware", "Desktop workstation with 8 cores and 16 logical processors"],
            ]
        )
        XCTAssertEqual(twoCol.count, 2)
        XCTAssertGreaterThanOrEqual(twoCol[0], 84.0)
        XCTAssertLessThanOrEqual(twoCol[0], 128.0)
        XCTAssertEqual(twoCol[1], 215.0)

        let threeCol = MarkdownTableLayout.columnWidths(
            headers: ["ID", "Name", "Notes"],
            rows: [["1", "Alpha", "A very long note that should wrap cleanly inside its bounded column width"]]
        )
        XCTAssertEqual(threeCol.count, 3)
        XCTAssertEqual(threeCol[0], 72.0)
        XCTAssertEqual(threeCol[2], 185.0)
        XCTAssertEqual(MarkdownTableLayout.columnWidths(headers: [], rows: []), [])
    }
}
