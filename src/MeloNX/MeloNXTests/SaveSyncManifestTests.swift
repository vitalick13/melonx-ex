import Foundation
import Testing
@testable import MeloNX

struct SaveSyncManifestTests {
    @Test func manifestNormalizesIdentifiersAndSortsFiles() throws {
        let first = try SaveSyncFileRecord(path: "zeta.dat", size: 12, sha256: String(repeating: "A", count: 64))
        let second = try SaveSyncFileRecord(path: "alpha.dat", size: 4, sha256: String(repeating: "b", count: 64))

        let manifest = try SaveSyncManifest(
            titleID: "010000000000abcd",
            saveDataID: "0000000000000abc",
            userID: "default-user",
            deviceID: "iphone",
            files: [first, second]
        )

        #expect(manifest.titleID == "010000000000ABCD")
        #expect(manifest.saveDataID == "0000000000000abc")
        #expect(manifest.files.map(\.path) == ["alpha.dat", "zeta.dat"])
        #expect(manifest.schemaVersion == SaveSyncManifest.currentSchemaVersion)
    }

    @Test func manifestDigestDoesNotDependOnInputFileOrder() throws {
        let a = try SaveSyncFileRecord(path: "a.bin", size: 1, sha256: String(repeating: "1", count: 64))
        let b = try SaveSyncFileRecord(path: "b.bin", size: 2, sha256: String(repeating: "2", count: 64))

        let first = try SaveSyncManifest(
            titleID: "0100000000000000",
            saveDataID: "0000000000000001",
            userID: "user",
            deviceID: "phone",
            files: [a, b]
        )
        let second = try SaveSyncManifest(
            titleID: "0100000000000000",
            saveDataID: "0000000000000001",
            userID: "user",
            deviceID: "pc",
            files: [b, a]
        )

        #expect(first.contentDigest == second.contentDigest)
    }

    @Test func manifestRejectsShortOrMalformedSwitchIdentifiers() {
        do {
            _ = try SaveSyncManifest(
                titleID: "0100abcd",
                saveDataID: "0000000000000001",
                userID: "user",
                deviceID: "phone",
                files: []
            )
            #expect(Bool(false))
        } catch {
            #expect(error is SaveSyncError)
        }
    }

    @Test func fileRecordsRejectDotSegmentsAfterNormalization() {
        do {
            _ = try SaveSyncFileRecord(
                path: "nested\\\\..\\\\outside.dat",
                size: 1,
                sha256: String(repeating: "0", count: 64)
            )
            #expect(Bool(false))
        } catch {
            #expect(error is SaveSyncError)
        }
    }

    @Test func fileRecordsRejectPathTraversal() {
        do {
            _ = try SaveSyncFileRecord(
                path: "../outside.dat",
                size: 1,
                sha256: String(repeating: "0", count: 64)
            )
            #expect(Bool(false))
        } catch {
            #expect(error is SaveSyncError)
        }
    }

    @Test func saveRootUsesOnlyValidatedSaveDataIDs() throws {
        let root = try SaveSyncNativeBridge.saveRoot(
            documentsDirectory: URL(fileURLWithPath: "/tmp/melonx-documents"),
            saveDataID: "00000000000000AF"
        )
        #expect(root.path.hasSuffix("/bis/user/save/00000000000000af"))

        do {
            _ = try SaveSyncNativeBridge.saveRoot(
                documentsDirectory: URL(fileURLWithPath: "/tmp/melonx-documents"),
                saveDataID: "../outside"
            )
            #expect(Bool(false))
        } catch {
            #expect(error is SaveSyncError)
        }
    }
}
