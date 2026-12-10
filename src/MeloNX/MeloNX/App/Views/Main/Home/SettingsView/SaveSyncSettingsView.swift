import SwiftUI
import UIKit

struct SaveSyncSettingsView: View {
    @StateObject private var auth = SaveSyncAuthManager.shared
    @State private var email = ""
    @State private var verificationCode = ""
    @State private var codeWasSent = false
    @State private var isWorking = false
    @State private var message: String?
    @State private var registeredDeviceID = UserDefaults.standard.string(forKey: "melonx.saveSync.serverDeviceID")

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
                    Text("Sign in with an email verification code to link MeloNX to your private save-sync account.")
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

                        Button {
                            Task { await sendCode() }
                        } label: {
                            if isWorking {
                                ProgressView()
                            } else {
                                Text("Send verification code")
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(isWorking || email.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

                        if codeWasSent {
                            TextField("Email verification code", text: $verificationCode)
                                .keyboardType(.numberPad)
                                .textFieldStyle(.roundedBorder)
                                .disabled(isWorking)

                            Button("Verify and Sign In") {
                                Task { await verifyCode() }
                            }
                            .buttonStyle(.bordered)
                            .disabled(isWorking || verificationCode.isEmpty)
                        }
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
        .navigationTitle("Save Sync")
        .navigationBarTitleDisplayMode(.inline)
    }

    @ViewBuilder
    private func statusRow(_ title: String, complete: Bool) -> some View {
        Label(title, systemImage: complete ? "checkmark.circle.fill" : "circle")
            .font(.subheadline)
            .foregroundStyle(complete ? Color.green : Color.secondary)
    }

    @MainActor
    private func sendCode() async {
        isWorking = true
        defer { isWorking = false }
        do {
            try await auth.requestEmailCode(email)
            codeWasSent = true
            message = "A verification code was requested. Check your email."
        } catch {
            message = "Request failed: \(error.localizedDescription)"
        }
    }

    @MainActor
    private func verifyCode() async {
        isWorking = true
        defer { isWorking = false }
        do {
            try await auth.verifyEmailCode(email: email, code: verificationCode)
            message = "Signed in successfully. Register this device to continue."
            verificationCode = ""
        } catch {
            message = "Sign-in failed: \(error.localizedDescription)"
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
        } catch {
            message = "Device registration failed: \(error.localizedDescription)"
        }
    }
}
