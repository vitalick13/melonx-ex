import Foundation
import CryptoKit

/// Writes a ZIP32 archive without loading the complete save into memory.
/// Files are stored uncompressed so the same format is portable across iOS and Windows.
enum SaveSyncArchive {
    static let maximumArchiveSize: Int64 = 536_870_912
    private static let maximumEntries = 65_535
    private static let bufferSize = 1024 * 1024
    private static let utf8Flag: UInt16 = 0x0800

    static func create(
        saveRoot: URL,
        manifest: SaveSyncManifest,
        destination: URL
    ) throws -> (byteSize: Int64, sha256: String) {
        try manifest.validate()
        guard manifest.files.count <= maximumEntries else {
            throw SaveSyncError.invalidManifest("A ZIP snapshot cannot contain more than 65,535 files.")
        }

        let root = saveRoot.standardizedFileURL
        let rootValues = try root.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
        guard rootValues.isDirectory == true, rootValues.isSymbolicLink != true else {
            throw SaveSyncError.invalidManifest("Save root is missing or is not a real directory.")
        }

        let manager = FileManager.default
        try manager.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
        if manager.fileExists(atPath: destination.path) {
            try manager.removeItem(at: destination)
        }
        guard manager.createFile(atPath: destination.path, contents: nil) else {
            throw SaveSyncError.invalidManifest("Could not create the temporary save archive.")
        }

        do {
            let output = try FileHandle(forWritingTo: destination)
            defer { try? output.close() }

            var centralDirectory = Data()
            var totalBytes: Int64 = 0

            for record in manifest.files {
                let name = Data(record.path.utf8)
                guard !name.isEmpty, name.count <= Int(UInt16.max) else {
                    throw SaveSyncError.invalidManifest("A save path is too long for ZIP.")
                }

                let fileURL = root.appendingPathComponent(record.path).standardizedFileURL
                let rootPrefix = root.path.hasSuffix("/") ? root.path : root.path + "/"
                guard fileURL.path.hasPrefix(rootPrefix) else {
                    throw SaveSyncError.unsafeDestination
                }

                let values = try fileURL.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey])
                guard values.isRegularFile == true, values.isSymbolicLink != true,
                      let fileSize = values.fileSize, Int64(fileSize) == record.size,
                      fileSize >= 0, UInt64(fileSize) <= UInt64(UInt32.max) else {
                    throw SaveSyncError.invalidManifest("Save file changed or is not a regular file: \(record.path)")
                }

                totalBytes = try checkedAdd(totalBytes, Int64(fileSize))
                guard totalBytes <= maximumArchiveSize else {
                    throw SaveSyncError.invalidManifest("Save data exceeds the 512 MiB cloud limit.")
                }

                let firstPass = try checksum(fileURL)
                guard firstPass.sha256 == record.sha256 else {
                    throw SaveSyncError.checksumMismatch(path: record.path)
                }

                let localOffset64 = output.offsetInFile
                guard localOffset64 <= UInt64(UInt32.max) else {
                    throw SaveSyncError.invalidManifest("ZIP archive exceeds the ZIP32 offset limit.")
                }
                let localOffset = UInt32(localOffset64)
                let size = UInt32(fileSize)
                let crc = firstPass.crc32

                var localHeader = Data()
                localHeader.appendLE(UInt32(0x04034b50))
                localHeader.appendLE(UInt16(20))
                localHeader.appendLE(utf8Flag)
                localHeader.appendLE(UInt16(0)) // Stored, no compression.
                localHeader.appendLE(UInt16(0)) // DOS time: 00:00:00.
                localHeader.appendLE(UInt16(0x0021)) // DOS date: 1980-01-01.
                localHeader.appendLE(crc)
                localHeader.appendLE(size)
                localHeader.appendLE(size)
                localHeader.appendLE(UInt16(name.count))
                localHeader.appendLE(UInt16(0))
                localHeader.append(name)
                try output.write(contentsOf: localHeader)

                let secondPass = try copyAndChecksum(fileURL, to: output)
                guard secondPass.sha256 == record.sha256,
                      secondPass.crc32 == firstPass.crc32 else {
                    throw SaveSyncError.checksumMismatch(path: record.path)
                }

                var central = Data()
                central.appendLE(UInt32(0x02014b50))
                central.appendLE(UInt16(0x0314)) // Unix, ZIP version 2.0.
                central.appendLE(UInt16(20))
                central.appendLE(utf8Flag)
                central.appendLE(UInt16(0))
                central.appendLE(UInt16(0))
                central.appendLE(UInt16(0x0021))
                central.appendLE(crc)
                central.appendLE(size)
                central.appendLE(size)
                central.appendLE(UInt16(name.count))
                central.appendLE(UInt16(0))
                central.appendLE(UInt16(0))
                central.appendLE(UInt16(0))
                central.appendLE(UInt16(0))
                central.appendLE(UInt32(0x81A40000)) // Regular file, 0644.
                central.appendLE(localOffset)
                central.append(name)
                centralDirectory.append(central)

                guard centralDirectory.count <= 64 * 1024 * 1024 else {
                    throw SaveSyncError.invalidManifest("ZIP central directory exceeds the safety limit.")
                }
            }

            let centralOffset64 = output.offsetInFile
            guard centralOffset64 <= UInt64(UInt32.max),
                  centralDirectory.count <= Int(UInt32.max) else {
                throw SaveSyncError.invalidManifest("ZIP archive exceeds the ZIP32 limit.")
            }
            try output.write(contentsOf: centralDirectory)

            var endRecord = Data()
            endRecord.appendLE(UInt32(0x06054b50))
            endRecord.appendLE(UInt16(0))
            endRecord.appendLE(UInt16(0))
            endRecord.appendLE(UInt16(manifest.files.count))
            endRecord.appendLE(UInt16(manifest.files.count))
            endRecord.appendLE(UInt32(centralDirectory.count))
            endRecord.appendLE(UInt32(centralOffset64))
            endRecord.appendLE(UInt16(0))
            try output.write(contentsOf: endRecord)
            try output.synchronize()
            try output.close()

            let archiveValues = try destination.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
            guard archiveValues.isRegularFile == true,
                  let archiveSize = archiveValues.fileSize,
                  archiveSize > 0, Int64(archiveSize) <= maximumArchiveSize else {
                throw SaveSyncError.invalidManifest("The generated archive is empty or exceeds 512 MiB.")
            }

            return (Int64(archiveSize), try checksum(destination).sha256)
        } catch {
            try? manager.removeItem(at: destination)
            throw error
        }
    }

    private static func checkedAdd(_ lhs: Int64, _ rhs: Int64) throws -> Int64 {
        let (result, overflow) = lhs.addingReportingOverflow(rhs)
        guard !overflow else {
            throw SaveSyncError.invalidManifest("Save size overflow.")
        }
        return result
    }

    private static func checksum(_ url: URL) throws -> (crc32: UInt32, sha256: String) {
        let input = try FileHandle(forReadingFrom: url)
        defer { try? input.close() }
        var state = DigestState()
        while true {
            let chunk = try input.read(upToCount: bufferSize) ?? Data()
            if chunk.isEmpty { break }
            state.update(chunk)
        }
        return state.finish()
    }

    private static func copyAndChecksum(
        _ sourceURL: URL,
        to output: FileHandle
    ) throws -> (crc32: UInt32, sha256: String) {
        let input = try FileHandle(forReadingFrom: sourceURL)
        defer { try? input.close() }
        var state = DigestState()
        while true {
            let chunk = try input.read(upToCount: bufferSize) ?? Data()
            if chunk.isEmpty { break }
            try output.write(contentsOf: chunk)
            state.update(chunk)
        }
        return state.finish()
    }

    private struct DigestState {
        private var crc: UInt32 = 0xffffffff
        private var sha = SHA256()

        mutating func update(_ data: Data) {
            for byte in data {
                let index = Int((crc ^ UInt32(byte)) & 0xff)
                crc = (crc >> 8) ^ Self.crcTable[index]
            }
            sha.update(data: data)
        }

        mutating func finish() -> (crc32: UInt32, sha256: String) {
            let crc32 = crc ^ 0xffffffff
            let digest = sha.finalize().map { String(format: "%02x", $0) }.joined()
            return (crc32, digest)
        }

        private static let crcTable: [UInt32] = (0..<256).map { value in
            var current = UInt32(value)
            for _ in 0..<8 {
                current = (current & 1) == 1
                    ? (current >> 1) ^ 0xedb88320
                    : current >> 1
            }
            return current
        }
    }
}

private extension Data {
    mutating func appendLE(_ value: UInt16) {
        append(UInt8(value & 0xff))
        append(UInt8((value >> 8) & 0xff))
    }

    mutating func appendLE(_ value: UInt32) {
        append(UInt8(value & 0xff))
        append(UInt8((value >> 8) & 0xff))
        append(UInt8((value >> 16) & 0xff))
        append(UInt8((value >> 24) & 0xff))
    }
}
