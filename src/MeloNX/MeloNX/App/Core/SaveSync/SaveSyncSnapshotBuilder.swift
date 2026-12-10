import Foundation
import CryptoKit

/// Builds a read-only inventory of a save directory. It never follows symbolic links
/// and never mutates the source save data.
struct SaveSyncSnapshotBuilder {
    private let fileManager: FileManager
    private let chunkSize = 1024 * 1024

    init(fileManager: FileManager = .default) {
        self.fileManager = fileManager
    }

    func buildManifest(
        saveRoot: URL,
        titleID: String,
        saveDataID: String,
        userID: String,
        deviceID: String,
        parentSnapshotID: UUID? = nil
    ) throws -> SaveSyncManifest {
        let root = saveRoot.standardizedFileURL
        let rootValues = try root.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
        guard rootValues.isDirectory == true, rootValues.isSymbolicLink != true else {
            throw SaveSyncError.invalidManifest("Save root is missing or is not a real directory.")
        }

        guard let enumerator = fileManager.enumerator(
            at: root,
            includingPropertiesForKeys: [.isRegularFileKey, .isDirectoryKey, .isSymbolicLinkKey, .fileSizeKey],
            options: [],
            errorHandler: { _, error in
                enumerationError = error
                return false
            }
        ) else {
            throw SaveSyncError.invalidManifest("Unable to enumerate save directory.")
        }

        var records: [SaveSyncFileRecord] = []
        var enumerationError: Error?

        for case let fileURL as URL in enumerator {
            let values = try fileURL.resourceValues(forKeys: [
                .isRegularFileKey, .isDirectoryKey, .isSymbolicLinkKey, .fileSizeKey
            ])

            if values.isSymbolicLink == true {
                enumerator.skipDescendants()
                throw SaveSyncError.invalidManifest("Symbolic links are not allowed in save snapshots.")
            }

            guard values.isRegularFile == true else {
                continue
            }

            let standardizedFilePath = fileURL.standardizedFileURL.path
            let rootPrefix = root.path.hasSuffix("/") ? root.path : root.path + "/"
            guard standardizedFilePath.hasPrefix(rootPrefix) else {
                throw SaveSyncError.unsafeDestination
            }
            let relativePath = String(standardizedFilePath.dropFirst(rootPrefix.count))

            guard !relativePath.isEmpty else {
                throw SaveSyncError.invalidManifest("Invalid relative file path.")
            }

            let digest = try hashFile(at: fileURL)
            let size = Int64(values.fileSize ?? 0)
            records.append(try SaveSyncFileRecord(path: relativePath, size: size, sha256: digest))
        }

        if let enumerationError {
            throw enumerationError
        }

        return try SaveSyncManifest(
            titleID: titleID,
            saveDataID: saveDataID,
            userID: userID,
            deviceID: deviceID,
            parentSnapshotID: parentSnapshotID,
            files: records
        )
    }

    private func hashFile(at url: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }

        var hasher = SHA256()
        while true {
            let chunk = try handle.read(upToCount: chunkSize) ?? Data()
            if chunk.isEmpty {
                break
            }
            hasher.update(data: chunk)
        }

        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }
}
