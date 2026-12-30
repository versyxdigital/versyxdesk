// swift-tools-version: 5.9
// Pure-Swift logic & unit-test package for VersyxDesk iOS.
// Runs directly on macOS CI (`swift test --package-path mobile/ios`) with zero UIKit,
// zero iOS Simulator boot, and zero XCFramework dependency.

import PackageDescription

let package = Package(
    name: "VersyxDeskLogic",
    platforms: [
        .iOS(.v17),
        .macOS(.v14)
    ],
    products: [
        .library(
            name: "VersyxDeskLogic",
            targets: ["VersyxDeskLogic"]
        )
    ],
    targets: [
        .target(
            name: "VersyxAtomics",
            path: "Sources/VersyxAtomics",
            publicHeadersPath: "include"
        ),
        .target(
            name: "VersyxDeskLogic",
            dependencies: ["VersyxAtomics"],
            path: "Sources/VersyxDeskLogic"
        ),
        .testTarget(
            name: "VersyxDeskLogicTests",
            dependencies: ["VersyxDeskLogic"],
            path: "Tests/VersyxDeskLogicTests"
        )
    ]
)
