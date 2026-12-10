import Foundation

struct SaveSyncUploadOutcome {
    let snapshotID: UUID?
    let byteSize: Int64
    let unchanged: Bool
}

enum SaveSyncCoordinatorError: LocalizedError {
    case deviceNotRegistered
    case cloudChanged

    var errorDescription: String? {
        switch self {
        case .deviceNotRegistered:
            return "Register this device before uploading saves."
        case .cloudChanged:
            return "The cloud save has changed on another device. Nothing was overwritten; restore or resolve the conflict first."
        }
    }
}

/// Publishes a manual snapshot only when the cloud head still matches this
/// installation's last acknowledged snapshot. This prevents blind overwrites.
@MainActor
final class SaveSyncCoordinator {
    static let shared = SaveSyncCoordinator()

    private struct HeadEnvelope: Decodable {
        let head: CloudHead?
    }

    private struct CloudHead: Decodable {
        let currentSnapshotID: UUID?

        enum CodingKeys: String, CodingKey {
            case currentSnapshotID = "current_snapshot_id"
        }
    }

    private init() {}

    func upload(entry: SaveSyncNativeEntry, saveRootOverride: URL? = nil) async throws -> SaveSyncUploadOutcome {
        let auth = SaveSyncAuthManager.shared
        guard let ownerID = auth.userID else {
            throw SaveSyncAuthError.notSignedIn
        }
        guard let deviceString = UserDefaults.standard.string(forKey: "melonx.saveSync.serverDeviceID"),
              let deviceID = UUID(uuidString: deviceString) else {
            throw SaveSyncCoordinatorError.deviceNotRegistered
        }

        let token = try await auth.currentAccessToken()
        let client = SaveSyncCloudClient(
            projectURL: SaveSyncConfiguration.projectURL,
            publishableKey: SaveSyncConfiguration.publishableKey,
            accessToken: token
        )

        let headData = try await client.fetchHead(
            titleID: entry.titleId,
            saveDataID: entry.saveDataId,
            profileID: entry.userId
        )
        let envelope = try JSONDecoder().decode(HeadEnvelope.self, from: headData)
        let remoteSnapshotID = envelope.head?.currentSnapshotID

        let baselineKey = baselineKey(ownerID: ownerID, entry: entry)
        let digestKey = baselineKey + ".digest"
        let acknowledgedSnapshotID = UserDefaults.standard.string(forKey: baselineKey)
            .flatMap(UUID.init(uuidString:))

        guard remoteSnapshotID == acknowledgedSnapshotID else {
            throw SaveSyncCoordinatorError.cloudChanged
        }

        let saveRoot: URL
        if let saveRootOverride {
            saveRoot = saveRootOverride
                .appendingPathComponent(entry.saveDataId.lowercased(), isDirectory: true)
                .appendingPathComponent("0", isDirectory: true)
                .standardizedFileURL
        } else {
            saveRoot = try SaveSyncNativeBridge.saveRoot(
                documentsDirectory: URL.documentsDirectory,
                saveDataID: entry.saveDataId
            )
        }
        let manifest = try SaveSyncSnapshotBuilder().buildManifest(
            saveRoot: saveRoot,
            titleID: entry.titleId,
            saveDataID: entry.saveDataId,
            userID: entry.userId,
            deviceID: deviceID.uuidString.lowercased(),
            parentSnapshotID: remoteSnapshotID
        )

        if remoteSnapshotID != nil,
           UserDefaults.standard.string(forKey: digestKey) == manifest.contentDigest {
            return SaveSyncUploadOutcome(snapshotID: remoteSnapshotID, byteSize: 0, unchanged: true)
        }

        let archiveURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("melonx-save-\(manifest.id.uuidString).zip")
        defer { try? FileManager.default.removeItem(at: archiveURL) }

        let archive = try SaveSyncArchive.create(
            saveRoot: saveRoot,
            manifest: manifest,
            destination: archiveURL
        )
        try await client.uploadArchive(
            fileURL: archiveURL,
            ownerID: ownerID,
            snapshotID: manifest.id
        )
        _ = try await client.commitSnapshot(
            manifest: manifest,
            deviceID: deviceID,
            archiveSHA256: archive.sha256,
            byteSize: archive.byteSize
        )

        UserDefaults.standard.set(manifest.id.uuidString.lowercased(), forKey: baselineKey)
        UserDefaults.standard.set(manifest.contentDigest, forKey: digestKey)
        return SaveSyncUploadOutcome(snapshotID: manifest.id, byteSize: archive.byteSize, unchanged: false)
    }

    private func baselineKey(ownerID: UUID, entry: SaveSyncNativeEntry) -> String {
        let identity = [
            ownerID.uuidString.lowercased(),
            entry.titleId.lowercased(),
            entry.saveDataId.lowercased(),
            entry.userId
        ].joined(separator: ".")
        return "melonx.saveSync.lastSnapshot.\(identity)"
    }
}
