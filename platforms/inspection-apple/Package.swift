// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "QiInspectionApple",
    platforms: [
        .macOS(.v13),
        .iOS(.v16),
    ],
    products: [
        .library(name: "QiInspectionBridge", targets: ["QiInspectionBridge"]),
    ],
    targets: [
        .systemLibrary(
            name: "CQiInspection",
            path: "Sources/CQiInspection"
        ),
        .target(
            name: "QiInspectionBridge",
            dependencies: ["CQiInspection"],
            path: "Sources/QiInspectionBridge"
        ),
        .testTarget(
            name: "QiInspectionBridgeTests",
            dependencies: ["QiInspectionBridge", "CQiInspection"],
            path: "Tests/QiInspectionBridgeTests"
        ),
    ]
)
