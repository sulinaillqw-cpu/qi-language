import Foundation
import XCTest
import CQiInspection
@testable import QiInspectionBridge

final class QiInspectionBridgeTests: XCTestCase {
    func testMacOSSwiftBridgeAddReloadEditDeleteRoundtrip() throws {
        XCTAssertEqual(qi_inspection_abi_version(), 1)

        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("qi-swift-bridge-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        do {
            let session = try QiInspectionSession(storageDirectory: tmpDir)
            defer { session.close() }

            let loaded = try session.submitAndWait(operation: ["operation": "reload"])
            XCTAssertEqual(loaded["outcome"] as? String, "reloaded")
            XCTAssertEqual(loaded["revision"] as? Int, 0)

            let added = try session.submitAndWait(operation: [
                "operation": "add",
                "draft": [
                    "title": "macOS Sensor Check",
                    "category": "safety",
                    "notes": "swift-ci-bridge"
                ]
            ])
            XCTAssertEqual(added["outcome"] as? String, "committed")
            XCTAssertEqual(added["revision"] as? Int, 1)
        }

        // Reopen fresh session against same SQLite directory to verify persistence.
        do {
            let reopened = try QiInspectionSession(storageDirectory: tmpDir)
            defer { reopened.close() }

            let reloaded = try reopened.submitAndWait(operation: ["operation": "reload"])
            XCTAssertEqual(reloaded["outcome"] as? String, "reloaded")
            XCTAssertEqual(reloaded["revision"] as? Int, 1)
            let snapshot = reloaded["snapshot"] as? [String: Any]
            let records = snapshot?["records"] as? [[String: Any]]
            XCTAssertEqual(records?.count, 1)
            XCTAssertEqual(records?.first?["title"] as? String, "macOS Sensor Check")

            let deleted = try reopened.submitAndWait(operation: [
                "operation": "delete",
                "id": 1
            ])
            XCTAssertEqual(deleted["outcome"] as? String, "committed")
            let afterSnap = deleted["snapshot"] as? [String: Any]
            XCTAssertEqual(afterSnap?["next_id"] as? Int, 2)
        }
    }
}
