import Foundation

/// Public client configuration. The publishable key is intended for app distribution;
/// access is still enforced by Supabase Auth, Edge Function JWT verification, and RLS.
enum SaveSyncConfiguration {
    static let projectURL = URL(string: "https://egouusprtqrbdjobunrg.supabase.co")!
    static let publishableKey = "sb_publishable_YtCuaIZmt6foaOPD5E_8Pg_kTdVoC0F"
}
