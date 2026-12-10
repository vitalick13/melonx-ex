import Foundation

struct SaveSyncNativeEntry: Decodable, Hashable, Identifiable {
    let titleId: String
    let saveDataId: String
    let userId: String

    var id: String { "\(titleId):\(saveDataId):\(userId)" }
}

/// Thin bridge to the LibHac save-data iterator in Ryujinx.Headless.SDL2.
enum SaveSyncNativeBridge {
    static func currentUserSaves() throws -> [SaveSyncNativeEntry] {
        guard let pointer = get_save_data_list() else {
            throw SaveSyncError.nativeBridgeUnavailable
        }
        defer { free_save_data_list(pointer) }

        let json = String(cString: pointer)
        return try JSONDecoder().decode([SaveSyncNativeEntry].self, from: Data(json.utf8))
    }

    static func saveRoot(documentsDirectory: URL, saveDataID: String) throws -> URL {
        let normalizedID = saveDataID.lowercased()
        guard normalizedID.range(of: "^[0-9a-f]{16}$", options: .regularExpression) != nil else {
            throw SaveSyncError.invalidManifest("Invalid SaveDataId: \(saveDataID)")
        }

        return documentsDirectory
            .appendingPathComponent("bis", isDirectory: true)
            .appendingPathComponent("user", isDirectory: true)
            .appendingPathComponent("save", isDirectory: true)
            .appendingPathComponent(normalizedID, isDirectory: true)
            .appendingPathComponent("0", isDirectory: true)
            .standardizedFileURL
    }
}
