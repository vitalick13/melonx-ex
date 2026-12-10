import Foundation
import Testing
@testable import MeloNX

struct SaveSyncArchiveTests {
    @Test func archiveWriterCreatesZipFromManifestInventory() throws {
        let manager = FileManager.default
        let root = manager.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: root) }

        let payload = Data("MeloNX save snapshot test".utf8)
        try payload.write(to: root.appendingPathComponent("save.dat"))
        let record = try SaveSyncFileRecord(
            path: "save.dat",
            size: Int64(payload.count),
            sha256: SaveSyncManifest.sha256(payload)
        )
        let manifest = try SaveSyncManifest(
            titleID: "0100000000000000",
            saveDataID: "0000000000000001",
            userID: "switch-profile",
            deviceID: UUID().uuidString,
            files: [record]
        )
        let archiveURL = manager.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).zip")
        defer { try? manager.removeItem(at: archiveURL) }

        let result = try SaveSyncArchive.create(
            saveRoot: root,
            manifest: manifest,
            destination: archiveURL
        )
        let handle = try FileHandle(forReadingFrom: archiveURL)
        defer { try? handle.close() }
        let signature = try handle.read(upToCount: 4)

        #expect(signature == Data([0x50, 0x4b, 0x03, 0x04]))
        #expect(result.byteSize > Int64(payload.count))
        #expect(result.sha256.count == 64)
    }
}
