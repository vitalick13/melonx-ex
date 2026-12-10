using System;

namespace Ryujinx.SaveSync;

/// <summary>
/// Public client configuration shared with MeloNX. This publishable key is not a
/// service-role secret; all access is still gated by the authenticated user JWT and RLS.
/// </summary>
public static class SaveSyncConfiguration
{
    public static readonly Uri ProjectUri = new("https://egouusprtqrbdjobunrg.supabase.co");
    public const string PublishableKey = "sb_publishable_YtCuaIZmt6foaOPD5E_8Pg_kTdVoC0F";
}
