import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct SaveSyncSettingsView: View {
    @StateObject private var auth = SaveSyncAuthManager.shared
    @State private var email = ""
    @State private var password = ""
    @State private var showSaveFolderPicker = false
    @State private var saveFolderBookmark = UserDefaults.standard.data(forKey: "melonx.saveSync.saveFolderBookmark")
    @State private var isWorking = false
    @State private var message: String?
    @State private var registeredDeviceID = UserDefaults.standard.string(forKey: "melonx.saveSync.serverDeviceID")
    @State private var saves: [SaveSyncNativeEntry] = []
    @State private var isRefreshingSaves = false
    @State private var uploadingSaveIDs: Set<String> = []

    private struct DeviceEnvelope: Decodable {
        let device: Device

        struct Device: Decodable {
            let id: UUID
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            GroupBox {
                VStack(alignment: .leading, spacing: 10) {
                    Label("Cloud Save Sync", systemImage: "arrow.triangle.2.circlepath")
                        .font(.headline)
                    Text("Sign in with your email address and password to link MeloNX to your private save-sync account.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Text("Only game save archives are intended for sync. Firmware, prod.keys, ROMs and emulator settings are excluded.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if auth.isSignedIn {
                GroupBox("Account") {
                    VStack(alignment: .leading, spacing: 12) {
                        Label(auth.email ?? "Signed in", systemImage: "checkmark.seal.fill")
                            .foregroundStyle(.green)
                        if let registeredDeviceID {
                            Text("This device is linked.")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                            Text(registeredDeviceID)
                                .font(.caption.monospaced())
                                .foregroundStyle(.secondary)
                        } else {
                            Text("This installation has not been registered yet.")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }

                        Button {
                            Task { await registerDevice() }
                        } label: {
                            if isWorking {
                                ProgressView()
                            } else {
                                Label("Register this device", systemImage: "iphone.and.arrow.forward")
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(isWorking)

                        Button("Sign Out", role: .destructive) {
                            Task {
                                await auth.signOut()
                                registeredDeviceID = nil
                                saves = []
                                UserDefaults.standard.removeObject(forKey: "melonx.saveSync.serverDeviceID")
                            }
                        }
                        .disabled(isWorking)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                GroupBox("Sign In") {
                    VStack(alignment: .leading, spacing: 12) {
                        TextField("Email address", text: $email)
                            .keyboardType(.emailAddress)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .textFieldStyle(.roundedBorder)
                            .disabled(isWorking)

                        SecureField("Password", text: $password)
                            .textFieldStyle(.roundedBorder)
                            .disabled(isWorking)

                        HStack {
                            Button {
                                Task { await signIn() }
                            } label: {
                                if isWorking {
                                    ProgressView()
                                } else {
                                    Text("Sign In")
                                }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(isWorking || email.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || password.isEmpty)

                            Button("Create Account") {
                                Task { await signUp() }
                            }
                            .buttonStyle(.bordered)
                            .disabled(isWorking || email.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || password.count < 6)
                        }

                        Text("Use the same email and password as the Windows companion. Your session is stored securely in the iOS Keychain.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }

            GroupBox("Save Folder") {
                VStack(alignment: .leading, spacing: 10) {
                    Text(saveFolderDescription)
                        .font(.footnote.monospaced())
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)

                    HStack {
                        Button {
                            showSaveFolderPicker = true
                        } label: {
                            Label("Choose save folder", systemImage: "folder")
                        }
                        .buttonStyle(.bordered)

                        if saveFolderBookmark != nil {
                            Button("Use MeloNX default") {
                                saveFolderBookmark = nil
                                UserDefaults.standard.removeObject(forKey: "melonx.saveSync.saveFolderBookmark")
                                message = "Using MeloNX's built-in save directory."
                            }
                            .buttonStyle(.bordered)
                        }
                    }

                    Text("Choose the folder that contains the per-game SaveDataId directories. MeloNX will show only saves found there and use those directories as the source for cloud backups. Cloud restore is not available yet.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if auth.isSignedIn {
                GroupBox("Game Saves") {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack {
                            Text("Save data detected by MeloNX")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button {
                                Task { await refreshSaves() }
                            } label: {
                                if isRefreshingSaves {
                                    ProgressView()
                                } else {
                                    Label("Refresh", systemImage: "arrow.clockwise")
                                }
                            }
                            .disabled(isRefreshingSaves || !uploadingSaveIDs.isEmpty)
                        }

                        if saves.isEmpty {
                            Text("No save data was found. Open a game at least once, then refresh this list.")
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        } else {
                            ForEach(saves) { entry in
                                HStack(alignment: .center, spacing: 12) {
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(entry.titleId.uppercased())
                                            .font(.subheadline.monospaced().weight(.semibold))
                                        Text("Save: \(entry.saveDataId)  •  Profile: \(entry.userId)")
                                            .font(.caption.monospaced())
                                            .foregroundStyle(.secondary)
                                            .textSelection(.enabled)
                                    }
                                    Spacer(minLength: 8)
                                    Button {
                                        Task { await uploadSave(entry) }
                                    } label: {
                                        if uploadingSaveIDs.contains(entry.id) {
                                            ProgressView()
                                        } else {
                                            Label("Back up", systemImage: "icloud.and.arrow.up")
                                        }
                                    }
                                    .buttonStyle(.bordered)
                                    .disabled(registeredDeviceID == nil || !uploadingSaveIDs.isEmpty)
                                }
                                .padding(.vertical, 5)
                            }
                        }

                        Text("Back up now uploads a verified snapshot to Nextenda Cloud. Automatic game-exit sync and cloud restore are not enabled yet.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }

            if let message {
                Text(message)
                    .font(.footnote)
                    .foregroundStyle(message.localizedCaseInsensitiveContains("failed") ? Color.red : Color.secondary)
                    .textSelection(.enabled)
            }

            GroupBox("Implementation Status") {
                VStack(alignment: .leading, spacing: 8) {
                    statusRow("Supabase account and secure session", complete: true)
                    statusRow("Device registration", complete: registeredDeviceID != nil)
                    statusRow("Cloud snapshot API and version control", complete: true)
                    statusRow("Automatic sync before launch / after exit", complete: false)
                    statusRow("Ryujinx Windows companion", complete: false)
                    statusRow("Verified restore with rollback", complete: false)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding()
        .frame(maxWidth: 720)
        .frame(maxWidth: .infinity, alignment: .center)
        .fileImporter(
            isPresented: $showSaveFolderPicker,
            allowedContentTypes: [.folder],
            allowsMultipleSelection: false
        ) { result in
            do {
                guard let url = try result.get().first else { return }
                let didStartAccess = url.startAccessingSecurityScopedResource()
                defer {
                    if didStartAccess {
                        url.stopAccessingSecurityScopedResource()
                    }
                }
                let bookmark = try url.bookmarkData()
                saveFolderBookmark = bookmark
                UserDefaults.standard.set(bookmark, forKey: "melonx.saveSync.saveFolderBookmark")
                message = "Save folder selected. MeloNX will use it for this game's save data."
            } catch {
                message = "Could not select save folder: \(error.localizedDescription)"
            }
        }
        .task { await refreshSaves() }
        .navigationTitle("Save Sync")
        .navigationBarTitleDisplayMode(.inline)
    }

    private var saveFolderDescription: String {
        guard let bookmark = saveFolderBookmark else {
            return "Default: MeloNX app storage / bis/user/save"
        }
        var isStale = false
        guard let url = try? URL(
            resolvingBookmarkData: bookmark,
            options: [],
            relativeTo: nil,
            bookmarkDataIsStale: &isStale
        ) else {
            return "Selected folder is unavailable. Choose it again."
        }
        return url.path
    }

    private func selectedSaveFolderURL() throws -> URL? {
        guard let bookmark = saveFolderBookmark else { return nil }
        var isStale = false
        let url = try URL(
            resolvingBookmarkData: bookmark,
            options: [],
            relativeTo: nil,
            bookmarkDataIsStale: &isStale
        )
        if isStale {
            let refreshed = try url.bookmarkData()
            saveFolderBookmark = refreshed
            UserDefaults.standard.set(refreshed, forKey: "melonx.saveSync.saveFolderBookmark")
        }
        return url
    }

    @ViewBuilder
    private func statusRow(_ title: String, complete: Bool) -> some View {
        Label(title, systemImage: complete ? "checkmark.circle.fill" : "circle")
            .font(.subheadline)
            .foregroundStyle(complete ? Color.green : Color.secondary)
    }

    @MainActor
    private func signIn() async {
        isWorking = true
        defer { isWorking = false }
        do {
            try await auth.signInWithPassword(email: email, password: password)
            password = ""
            message = "Signed in successfully. Register this device to continue."
            await refreshSaves()
        } catch {
            message = "Sign-in failed: \(error.localizedDescription)"
        }
    }

    @MainActor
    private func signUp() async {
        isWorking = true
        defer { isWorking = false }
        do {
            try await auth.signUpWithPassword(email: email, password: password)
            password = ""
            message = "Account created and signed in. Register this device to continue."
            await refreshSaves()
        } catch {
            message = "Account creation failed: \(error.localizedDescription)"
        }
    }

    @MainActor
    private func refreshSaves() async {
        guard auth.isSignedIn else {
            saves = []
            return
        }
        isRefreshingSaves = true
        defer { isRefreshingSaves = false }
        do {
            let selectedRoot = try selectedSaveFolderURL()
            let didStartAccess = selectedRoot?.startAccessingSecurityScopedResource() ?? false
            guard selectedRoot == nil || didStartAccess else {
                throw NSError(
                    domain: "MeloNX.SaveSync",
                    code: 1,
                    userInfo: [NSLocalizedDescriptionKey: "MeloNX could not access the selected save folder. Choose it again."]
                )
            }
            defer {
                if didStartAccess, let selectedRoot {
                    selectedRoot.stopAccessingSecurityScopedResource()
                }
            }

            let discovered = try SaveSyncNativeBridge.currentUserSaves()
            let available = discovered.filter { entry in
                guard let selectedRoot else { return true }
                let saveDirectory = selectedRoot
                    .appendingPathComponent(entry.saveDataId.lowercased(), isDirectory: true)
                    .appendingPathComponent("0", isDirectory: true)
                var isDirectory: ObjCBool = false
                return FileManager.default.fileExists(
                    atPath: saveDirectory.path,
                    isDirectory: &isDirectory
                ) && isDirectory.boolValue
            }
            saves = available.sorted {
                if $0.titleId != $1.titleId { return $0.titleId < $1.titleId }
                if $0.userId != $1.userId { return $0.userId < $1.userId }
                return $0.saveDataId < $1.saveDataId
            }
        } catch {
            message = "Could not read game saves: \(error.localizedDescription)"
        }
    }

    @MainActor
    private func uploadSave(_ entry: SaveSyncNativeEntry) async {
        guard registeredDeviceID != nil else {
            message = "Register this device before uploading saves."
            return
        }
        uploadingSaveIDs.insert(entry.id)
        defer { uploadingSaveIDs.remove(entry.id) }
        do {
            let saveRootOverride = try selectedSaveFolderURL()
            let didStartAccess = saveRootOverride?.startAccessingSecurityScopedResource() ?? false
            guard saveRootOverride == nil || didStartAccess else {
                throw NSError(
                    domain: "MeloNX.SaveSync",
                    code: 2,
                    userInfo: [NSLocalizedDescriptionKey: "MeloNX could not access the selected save folder. Choose it again."]
                )
            }
            defer {
                if didStartAccess, let saveRootOverride {
                    saveRootOverride.stopAccessingSecurityScopedResource()
                }
            }
            let outcome = try await SaveSyncCoordinator.shared.upload(
                entry: entry,
                saveRootOverride: saveRootOverride
            )
            if outcome.unchanged {
                message = "This save is already up to date in Nextenda Cloud."
            } else {
                let megabytes = Double(outcome.byteSize) / 1_048_576
                message = String(format: "Cloud backup uploaded successfully (%.2f MB).", megabytes)
            }
        } catch {
            message = "Cloud backup failed: \(error.localizedDescription)"
        }
    }

    @MainActor
    private func registerDevice() async {
        isWorking = true
        defer { isWorking = false }
        do {
            let token = try await auth.currentAccessToken()
            let client = SaveSyncCloudClient(
                projectURL: SaveSyncConfiguration.projectURL,
                publishableKey: SaveSyncConfiguration.publishableKey,
                accessToken: token
            )
            let keyName = "melonx.saveSync.installationKey"
            let deviceKey: String
            if let existing = UserDefaults.standard.string(forKey: keyName) {
                deviceKey = existing
            } else {
                deviceKey = UUID().uuidString.lowercased()
                UserDefaults.standard.set(deviceKey, forKey: keyName)
            }

            let data = try await client.registerDevice(
                deviceKey: deviceKey,
                platform: "ios",
                deviceName: UIDevice.current.name
            )
            let decoded = try JSONDecoder().decode(DeviceEnvelope.self, from: data)
            let identifier = decoded.device.id.uuidString.lowercased()
            UserDefaults.standard.set(identifier, forKey: "melonx.saveSync.serverDeviceID")
            registeredDeviceID = identifier
            message = "This installation is now linked to your cloud account."
            await refreshSaves()
        } catch {
            message = "Device registration failed: \(error.localizedDescription)"
        }
    }
}
