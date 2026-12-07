import Foundation
import CQiInspection

public enum QiBridgeError: Error, LocalizedError {
    case invalidUtf8
    case bridgeError(String)
    case timeout(Int64)

    public var errorDescription: String? {
        switch self {
        case .invalidUtf8: return "Invalid UTF-8 payload"
        case .bridgeError(let message): return message
        case .timeout(let requestId): return "Request \(requestId) timed out"
        }
    }
}

/// Idiomatic Swift wrapper around `qi_inspection_apple` C ABI.
/// Shares the identical Qi business rules and SQLite session core used by Windows and Android.
public final class QiInspectionSession {
    private var handle: Int64 = 0
    private var nextRequestId: Int64 = 1

    public init(storageDirectory: URL) throws {
        let pathBytes = Array(storageDirectory.path.utf8)
        var errBuf = QiByteBuffer(ptr: nil, len: 0, cap: 0)
        let created = pathBytes.withUnsafeBufferPointer { buf in
            qi_inspection_create(buf.baseAddress, buf.count, &errBuf)
        }
        defer { qi_inspection_buffer_free(errBuf) }
        guard created > 0 else {
            let text = Self.decodeBuffer(errBuf) ?? "unknown create failure"
            throw QiBridgeError.bridgeError(text)
        }
        self.handle = created
    }

    deinit {
        close()
    }

    public func close() {
        guard handle > 0 else { return }
        var errBuf = QiByteBuffer(ptr: nil, len: 0, cap: 0)
        _ = qi_inspection_close(handle, &errBuf)
        qi_inspection_buffer_free(errBuf)
        handle = 0
    }

    public func submitAndWait(
        operation: [String: Any],
        attachment: Data = Data(),
        timeoutSeconds: TimeInterval = 30.0
    ) throws -> [String: Any] {
        let requestId = nextRequestId
        nextRequestId += 1
        var envelope = operation
        envelope["protocol_version"] = 1
        envelope["request_id"] = requestId

        let envData = try JSONSerialization.data(withJSONObject: envelope, options: [])
        let ackData: Data = envData.withUnsafeBytes { envRaw in
            attachment.withUnsafeBytes { attRaw in
                let buf = qi_inspection_submit(
                    handle,
                    envRaw.bindMemory(to: UInt8.self).baseAddress,
                    envData.count,
                    attRaw.bindMemory(to: UInt8.self).baseAddress,
                    attachment.count
                )
                defer { qi_inspection_buffer_free(buf) }
                return Self.copyBuffer(buf)
            }
        }
        let ackObj = try JSONSerialization.jsonObject(with: ackData) as? [String: Any] ?? [:]
        guard (ackObj["outcome"] as? String) == "accepted" else {
            throw QiBridgeError.bridgeError(String(data: ackData, encoding: .utf8) ?? "rejected")
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while Date() < deadline {
            let polledData: Data = {
                let buf = qi_inspection_poll(handle, requestId)
                defer { qi_inspection_buffer_free(buf) }
                return Self.copyBuffer(buf)
            }()
            let obj = try JSONSerialization.jsonObject(with: polledData) as? [String: Any] ?? [:]
            if (obj["outcome"] as? String) != "pending" {
                return obj
            }
            Thread.sleep(forTimeInterval: 0.005)
        }
        throw QiBridgeError.timeout(requestId)
    }

    public func cancel(requestId: Int64) -> String {
        let buf = qi_inspection_cancel(handle, requestId)
        defer { qi_inspection_buffer_free(buf) }
        return Self.decodeBuffer(buf) ?? "{}"
    }

    private static func copyBuffer(_ buf: QiByteBuffer) -> Data {
        guard let ptr = buf.ptr, buf.len > 0 else { return Data() }
        return Data(bytes: ptr, count: buf.len)
    }

    private static func decodeBuffer(_ buf: QiByteBuffer) -> String? {
        guard let ptr = buf.ptr, buf.len > 0 else { return nil }
        return String(bytes: UnsafeBufferPointer(start: ptr, count: buf.len), encoding: .utf8)
    }
}
