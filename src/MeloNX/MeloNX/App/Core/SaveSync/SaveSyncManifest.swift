import Foundation
import CryptoKit

/// Metadata for one file inside a save snapshot. Paths are relative to the save root.
struct SaveSyncFileRecord: Codable, Hashable, Identifiable {
    let path: String
    let size: Int64
    let sha256: String

    var id: String { path }

    init(path: String, size: Int64, sha256: String) throws {
        let normalized = path.replacingOccurrences(of: "\\", with: "/")
        let components = normalized.split(separator: "/", omittingEmptySubsequences: false)
        guard !normalized.isEmpty,
              !normalized.hasPrefix("/"),
              !normalized.contains("\0"),
              components.allSatisfy({ !$0.isEmpty && $0 != "." && $0 != ".." }),
              size >= 0,
              sha256.count == 64,
              sha256.allSatisfy({ $0.isHexDigit }) else {
            throw SaveSyncError.invalidManifest("Invalid file record: \(path)")
        }

        self.path = normalized
        self.size = size
        self.sha256 = sha256.lowercased()
    }
}

/// Immutable description of a save snapshot. The cloud transport is deliberately
/// kept out of this type so the same format can be used by MeloNX and the Ryujinx PC client.
struct SaveSyncManifest: Codable, Hashable, Identifiable {
    static let currentSchemaVersion = 1

    let id: UUID
    let schemaVersion: Int
    let titleID: String
    let saveDataID: String
    let userID: String
    let deviceID: String
    let createdAt: Date
    let parentSnapshotID: UUID?
    let files: [SaveSyncFileRecord]

    init(
        id: UUID = UUID(),
        titleID: String,
        saveDataID: String,
        userID: String,
        deviceID: String,
        createdAt: Date = Date(),
        parentSnapshotID: UUID? = nil,
        files: [SaveSyncFileRecord]
    ) throws {
        let normalizedTitleID = titleID.uppercased()
        let normalizedSaveDataID = saveDataID.lowercased()

        guard normalizedTitleID.range(of: "^[0-9A-F]{16}$", options: .regularExpression) != nil,
              normalizedSaveDataID.range(of: "^[0-9a-f]{16}$", options: .regularExpression) != nil,
              !userID.isEmpty,
              !deviceID.isEmpty else {
            throw SaveSyncError.invalidManifest("Missing game, save, user, or device identity.")
        }

        let paths = files.map(\.path)
        guard Set(paths).count == paths.count else {
            throw SaveSyncError.invalidManifest("Duplicate paths in snapshot.")
        }

        self.id = id
        self.schemaVersion = Self.currentSchemaVersion
        self.titleID = normalizedTitleID
        self.saveDataID = normalizedSaveDataID
        self.userID = userID
        self.deviceID = deviceID
        self.createdAt = createdAt
        self.parentSnapshotID = parentSnapshotID
        self.files = files.sorted { $0.path < $1.path }
    }

    /// Stable digest of the canonicalized file inventory, independent of JSON key order.
    var contentDigest: String {
        let inventory = files
            .sorted { $0.path < $1.path }
            .map { "\($0.path)\u{0}\($0.size)\u{0}\($0.sha256)" }
            .joined(separator: "\u{0}")
        return Self.sha256(Data(inventory.utf8))
    }

    static func sha256(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    func validate() throws {
        guard schemaVersion == Self.currentSchemaVersion else {
            throw SaveSyncError.unsupportedSchema(schemaVersion)
        }

        let paths = files.map(\.path)
        guard Set(paths).count == paths.count else {
            throw SaveSyncError.invalidManifest("Duplicate paths in snapshot.")
        }

        for file in files {
            let validated = try SaveSyncFileRecord(path: file.path, size: file.size, sha256: file.sha256)
            guard validated.path == file.path else {
                throw SaveSyncError.invalidManifest("File paths must already be normalized.")
            }
        }
    }
}

enum SaveSyncError: LocalizedError {
    case invalidManifest(String)
    case unsupportedSchema(Int)
    case checksumMismatch(path: String)
    case concurrentUpdate
    case unsafeDestination
    case nativeBridgeUnavailable

    var errorDescription: String? {
        switch self {
        case .invalidManifest(let reason):
            return "Invalid save-sync manifest: \(reason)"
        case .unsupportedSchema(let version):
            return "Unsupported save-sync schema version: \(version)"
        case .checksumMismatch(let path):
            return "Save checksum mismatch: \(path)"
        case .concurrentUpdate:
            return "The cloud save changed while this device was preparing an update."
        case .unsafeDestination:
            return "The save destination is outside the configured save directory."
        case .nativeBridgeUnavailable:
            return "Ryujinx could not provide the current user's save inventory."
        }
    }
}
