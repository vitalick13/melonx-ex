import Foundation
import CryptoKit

/// Authenticated HTTP transport for the MeloNX save-sync service.
/// Pass the current Supabase access token; never pass a service-role key to this type.
final class SaveSyncCloudClient {
    enum ClientError: LocalizedError {
        case invalidResponse
        case httpError(Int, String)
        case archiveTooLarge
        case invalidArchive

        var errorDescription: String? {
            switch self {
            case .invalidResponse:
                return "The save-sync service returned an invalid response."
            case .httpError(let status, let message):
                return "Save-sync request failed (HTTP \(status)): \(message)"
            case .archiveTooLarge:
                return "The save archive exceeds the 512 MB cloud limit."
            case .invalidArchive:
                return "The save archive is missing or is not a regular file."
            }
        }
    }

    private let projectURL: URL
    private let publishableKey: String
    private let accessToken: String
    private let session: URLSession

    init(
        projectURL: URL,
        publishableKey: String,
        accessToken: String,
        session: URLSession = .shared
    ) {
        self.projectURL = projectURL
        self.publishableKey = publishableKey
        self.accessToken = accessToken
        self.session = session
    }

    /// Registers or refreshes this installation and returns the server device record.
    func registerDevice(
        deviceKey: String,
        platform: String,
        deviceName: String
    ) async throws -> Data {
        struct Body: Encodable {
            let action = "register_device"
            let device_key: String
            let platform: String
            let device_name: String
        }
        return try await invoke(Body(
            device_key: deviceKey,
            platform: platform,
            device_name: deviceName
        ))
    }

    /// Returns the current cloud head and its manifest, if one exists.
    func fetchHead(
        titleID: String,
        saveDataID: String,
        profileID: String
    ) async throws -> Data {
        struct Body: Encodable {
            let action = "get_head"
            let title_id: String
            let save_data_id: String
            let profile_id: String
        }
        return try await invoke(Body(
            title_id: titleID,
            save_data_id: saveDataID,
            profile_id: profileID
        ))
    }

    /// Uploads a prebuilt ZIP archive to the private bucket.
    /// The caller must compute SHA-256 and construct the manifest before committing it.
    func uploadArchive(fileURL: URL, ownerID: UUID, snapshotID: UUID) async throws {
        let values = try fileURL.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        guard values.isRegularFile == true, let size = values.fileSize, size >= 0 else {
            throw ClientError.invalidArchive
        }
        guard size <= 536_870_912 else {
            throw ClientError.archiveTooLarge
        }

        let objectPath = "\(ownerID.uuidString.lowercased())/\(snapshotID.uuidString.lowercased()).zip"
        var request = URLRequest(url: try storageObjectURL(path: objectPath))
        request.httpMethod = "POST"
        request.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        request.setValue(publishableKey, forHTTPHeaderField: "apikey")
        request.setValue("application/zip", forHTTPHeaderField: "Content-Type")
        request.setValue("false", forHTTPHeaderField: "x-upsert")

        let (_, response) = try await session.upload(for: request, fromFile: fileURL)
        try validate(response)
    }

    /// Downloads a snapshot to a staging path and verifies the archive SHA-256 before returning.
    /// The caller should apply it with a same-volume directory swap and keep a rollback copy.
    func downloadArchive(
        ownerID: UUID,
        snapshotID: UUID,
        expectedSHA256: String,
        expectedByteSize: Int64,
        to stagingURL: URL
    ) async throws {
        guard expectedSHA256.range(of: "^[0-9a-f]{64}$", options: .regularExpression) != nil,
              expectedByteSize >= 0, expectedByteSize <= 536_870_912 else {
            throw SaveSyncError.invalidManifest("Invalid expected archive checksum or size.")
        }
        let objectPath = "\(ownerID.uuidString.lowercased())/\(snapshotID.uuidString.lowercased()).zip"
        var request = URLRequest(url: try storageObjectURL(path: objectPath, authenticatedDownload: true))
        request.httpMethod = "GET"
        request.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        request.setValue(publishableKey, forHTTPHeaderField: "apikey")

        let (temporaryURL, response) = try await session.download(for: request)
        try validate(response)
        let values = try temporaryURL.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        guard values.isRegularFile == true, let size = values.fileSize,
              size == expectedByteSize else {
            throw ClientError.invalidArchive
        }

        let handle = try FileHandle(forReadingFrom: temporaryURL)
        defer { try? handle.close() }
        var hasher = SHA256()
        while true {
            let chunk = try handle.read(upToCount: 1024 * 1024) ?? Data()
            if chunk.isEmpty { break }
            hasher.update(data: chunk)
        }
        let actualSHA256 = hasher.finalize().map { String(format: "%02x", $0) }.joined()
        guard actualSHA256 == expectedSHA256 else {
            throw SaveSyncError.checksumMismatch(path: snapshotID.uuidString)
        }

        let fileManager = FileManager.default
        try fileManager.createDirectory(
            at: stagingURL.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        guard !fileManager.fileExists(atPath: stagingURL.path) else {
            throw ClientError.invalidArchive
        }
        try fileManager.moveItem(at: temporaryURL, to: stagingURL)
    }

    /// Records an already-uploaded archive and atomically advances the cloud head.
    /// A 409 means another device advanced the head; fetch it and resolve the conflict.
    func commitSnapshot(
        manifest: SaveSyncManifest,
        deviceID: UUID,
        archiveSHA256: String,
        byteSize: Int64
    ) async throws -> Data {
        struct Body: Encodable {
            let action = "commit_snapshot"
            let device_id: String
            let snapshot_id: String
            let title_id: String
            let save_data_id: String
            let profile_id: String
            let parent_snapshot_id: String?
            let archive_sha256: String
            let manifest: SaveSyncManifest
            let byte_size: Int64
        }

        try manifest.validate()
        guard archiveSHA256.range(of: "^[0-9a-f]{64}$", options: .regularExpression) != nil,
              byteSize >= 0, byteSize <= 536_870_912 else {
            throw SaveSyncError.invalidManifest("Invalid archive checksum or size.")
        }

        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        let body = Body(
            device_id: deviceID.uuidString.lowercased(),
            snapshot_id: manifest.id.uuidString.lowercased(),
            title_id: manifest.titleID,
            save_data_id: manifest.saveDataID,
            profile_id: manifest.userID,
            parent_snapshot_id: manifest.parentSnapshotID?.uuidString.lowercased(),
            archive_sha256: archiveSHA256,
            manifest: manifest,
            byte_size: byteSize
        )
        return try await invoke(body, encoder: encoder)
    }

    private func invoke<Body: Encodable>(
        _ body: Body,
        encoder: JSONEncoder = JSONEncoder()
    ) async throws -> Data {
        var request = URLRequest(url: try serviceURL(path: "/functions/v1/save-sync"))
        request.httpMethod = "POST"
        request.setValue("Bearer \(accessToken)", forHTTPHeaderField: "Authorization")
        request.setValue(publishableKey, forHTTPHeaderField: "apikey")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try encoder.encode(body)

        let (data, response) = try await session.data(for: request)
        try validate(response, data: data)
        return data
    }

    private func validate(_ response: URLResponse, data: Data? = nil) throws {
        guard let http = response as? HTTPURLResponse else {
            throw ClientError.invalidResponse
        }
        guard (200..<300).contains(http.statusCode) else {
            let message = data.flatMap { String(data: $0, encoding: .utf8) } ?? http.localizedString(forStatusCode: http.statusCode)
            throw ClientError.httpError(http.statusCode, message)
        }
    }

    private func serviceURL(path: String) throws -> URL {
        guard var components = URLComponents(url: projectURL, resolvingAgainstBaseURL: false) else {
            throw ClientError.invalidResponse
        }
        components.path = path
        guard let url = components.url else { throw ClientError.invalidResponse }
        return url
    }

    private func storageObjectURL(path: String, authenticatedDownload: Bool = false) throws -> URL {
        let encodedPath = path
            .split(separator: "/")
            .map { $0.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? String($0) }
            .joined(separator: "/")
        let accessPath = authenticatedDownload ? "authenticated/" : ""
        return try serviceURL(path: "/storage/v1/object/\(accessPath)melonx-save-snapshots/\(encodedPath)")
    }
}
