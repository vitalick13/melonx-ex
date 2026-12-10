import Foundation
import Combine
import Security

@MainActor
final class SaveSyncAuthManager: ObservableObject {
    static let shared = SaveSyncAuthManager()

    @Published private(set) var email: String?
    @Published private(set) var userID: UUID?
    @Published private(set) var isSignedIn = false

    private struct StoredSession: Codable {
        let accessToken: String
        let refreshToken: String
        let expiresAt: Date
        let email: String?
        let userID: UUID
    }

    private struct AuthUser: Decodable {
        let id: UUID
        let email: String?
    }

    private struct AuthResponse: Decodable {
        let accessToken: String
        let refreshToken: String
        let expiresAt: Double?
        let expiresIn: Double?
        let user: AuthUser

        enum CodingKeys: String, CodingKey {
            case accessToken = "access_token"
            case refreshToken = "refresh_token"
            case expiresAt = "expires_at"
            case expiresIn = "expires_in"
            case user
        }
    }

    private struct PasswordRequest: Encodable {
        let email: String
        let password: String
    }

    private struct RefreshRequest: Encodable {
        let refreshToken: String

        enum CodingKeys: String, CodingKey {
            case refreshToken = "refresh_token"
        }
    }

    private var session: StoredSession?

    private init() {
        if let data = Self.readKeychain(),
           let stored = try? JSONDecoder().decode(StoredSession.self, from: data) {
            session = stored
            email = stored.email
            userID = stored.userID
            isSignedIn = true
        }
    }

    func signInWithPassword(email rawEmail: String, password: String) async throws {
        let normalizedEmail = try normalized(rawEmail)
        guard !password.isEmpty else { throw SaveSyncAuthError.invalidPassword }

        let body = try JSONEncoder().encode(PasswordRequest(email: normalizedEmail, password: password))
        let data = try await perform(
            path: "/auth/v1/token?grant_type=password",
            method: "POST",
            body: body
        )
        try storeSession(from: data)
    }

    func signUpWithPassword(email rawEmail: String, password: String) async throws {
        let normalizedEmail = try normalized(rawEmail)
        guard password.count >= 6 else { throw SaveSyncAuthError.passwordTooShort }

        let body = try JSONEncoder().encode(PasswordRequest(email: normalizedEmail, password: password))
        let data = try await perform(path: "/auth/v1/signup", method: "POST", body: body)
        guard let payload = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let accessToken = payload["access_token"] as? String,
              !accessToken.isEmpty else {
            throw SaveSyncAuthError.emailConfirmationRequired
        }
        try storeSession(from: data)
    }

    private func normalized(_ rawEmail: String) throws -> String {
        let value = rawEmail.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard value.contains("@"), value.count <= 254 else {
            throw SaveSyncAuthError.invalidEmail
        }
        return value
    }

    func currentAccessToken() async throws -> String {
        guard let current = session else { throw SaveSyncAuthError.notSignedIn }
        if current.expiresAt.timeIntervalSinceNow > 60 {
            return current.accessToken
        }

        let body = try JSONEncoder().encode(RefreshRequest(refreshToken: current.refreshToken))
        let data = try await perform(
            path: "/auth/v1/token?grant_type=refresh_token",
            method: "POST",
            body: body
        )
        try storeSession(from: data)
        guard let refreshed = session else { throw SaveSyncAuthError.notSignedIn }
        return refreshed.accessToken
    }

    func signOut() async {
        if let token = session?.accessToken {
            var request = URLRequest(url: URL(string: "/auth/v1/logout", relativeTo: SaveSyncConfiguration.projectURL)!)
            request.httpMethod = "POST"
            request.setValue(SaveSyncConfiguration.publishableKey, forHTTPHeaderField: "apikey")
            request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            _ = try? await URLSession.shared.data(for: request)
        }
        session = nil
        email = nil
        userID = nil
        isSignedIn = false
        Self.deleteKeychain()
    }

    private func storeSession(from data: Data) throws {
        let decoded = try JSONDecoder().decode(AuthResponse.self, from: data)
        let expiry = decoded.expiresAt.map(Date.init(timeIntervalSince1970:))
            ?? Date().addingTimeInterval(decoded.expiresIn ?? 3600)
        let stored = StoredSession(
            accessToken: decoded.accessToken,
            refreshToken: decoded.refreshToken,
            expiresAt: expiry,
            email: decoded.user.email,
            userID: decoded.user.id
        )
        let encoded = try JSONEncoder().encode(stored)
        try Self.writeKeychain(encoded)
        session = stored
        email = stored.email
        userID = stored.userID
        isSignedIn = true
    }

    private func perform(path: String, method: String, body: Data) async throws -> Data {
        guard let url = URL(string: path, relativeTo: SaveSyncConfiguration.projectURL)?.absoluteURL else {
            throw SaveSyncAuthError.invalidResponse
        }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue(SaveSyncConfiguration.publishableKey, forHTTPHeaderField: "apikey")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = body

        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw SaveSyncAuthError.invalidResponse
        }
        guard (200..<300).contains(http.statusCode) else {
            let message = String(data: data, encoding: .utf8) ?? HTTPURLResponse.localizedString(forStatusCode: http.statusCode)
            throw SaveSyncAuthError.serverError(http.statusCode, message)
        }
        return data
    }

    private static var keychainQuery: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Bundle.main.bundleIdentifier ?? "MeloNX",
            kSecAttrAccount as String: "melonx-save-sync-session"
        ]
    }

    private static func readKeychain() -> Data? {
        var query = keychainQuery
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess else {
            return nil
        }
        return result as? Data
    }

    private static func writeKeychain(_ data: Data) throws {
        let attributes: [String: Any] = [kSecValueData as String: data]
        let updateStatus = SecItemUpdate(keychainQuery as CFDictionary, attributes as CFDictionary)
        if updateStatus == errSecItemNotFound {
            var item = keychainQuery
            item[kSecValueData as String] = data
            item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            let addStatus = SecItemAdd(item as CFDictionary, nil)
            guard addStatus == errSecSuccess else {
                throw SaveSyncAuthError.keychainError(addStatus)
            }
        } else if updateStatus != errSecSuccess {
            throw SaveSyncAuthError.keychainError(updateStatus)
        }
    }

    private static func deleteKeychain() {
        SecItemDelete(keychainQuery as CFDictionary)
    }
}

enum SaveSyncAuthError: LocalizedError {
    case invalidEmail
    case invalidPassword
    case passwordTooShort
    case emailConfirmationRequired
    case notSignedIn
    case invalidResponse
    case serverError(Int, String)
    case keychainError(OSStatus)

    var errorDescription: String? {
        switch self {
        case .invalidEmail:
            return "Enter a valid email address."
        case .invalidPassword:
            return "Enter your account password."
        case .passwordTooShort:
            return "Password must contain at least 6 characters."
        case .emailConfirmationRequired:
            return "Account created, but Supabase did not return a session. Disable Confirm Email in Supabase Auth to sign in immediately with email and password."
        case .notSignedIn:
            return "Sign in to your MeloNX Sync account first."
        case .invalidResponse:
            return "The authentication service returned an invalid response."
        case .serverError(let status, let message):
            return "Authentication failed (HTTP \(status)): \(message)"
        case .keychainError(let status):
            return "Could not securely save the sign-in session (Keychain status \(status))."
        }
    }
}
