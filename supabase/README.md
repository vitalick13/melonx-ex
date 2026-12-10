# MeloNX cloud save sync

This branch contains the first cloud transport layer for MeloNX save synchronization.

## Supabase deployment

- Project ref: `egouusprtqrbdjobunrg`
- Region: `eu-west-1`
- Edge Function: `save-sync` (JWT verification enabled)
- Private Storage bucket: `melonx-save-snapshots`
- Bucket object path: `<authenticated-user-uuid>/<snapshot-uuid>.zip`
- Maximum archive size: 512 MiB

The service uses the signed-in Supabase user's access token. Client applications must use a publishable key and must never embed a Supabase secret/service-role key.

## Edge Function actions

POST JSON to `/functions/v1/save-sync` with both `Authorization: Bearer <access-token>` and `apikey: <publishable-key>`.

### Register a device

```json
{
  "action": "register_device",
  "device_key": "stable-installation-identifier",
  "platform": "ios",
  "device_name": "MeloNX on iPhone"
}
```

The response contains the server-side device UUID. Keep it with the authenticated installation.

### Read the cloud head

```json
{
  "action": "get_head",
  "title_id": "0100000000010000",
  "save_data_id": "0000000000000001",
  "profile_id": "switch-profile-identifier"
}
```

The response contains the current head and the manifest for its snapshot, or a null head if the game has not been synchronized.

### Publish a snapshot

1. Build a manifest and a ZIP archive containing only the selected game's save directory.
2. Compute SHA-256 for the ZIP archive and for every file in the manifest.
3. Upload the ZIP to the private Storage bucket at `<auth-user-uuid>/<snapshot-uuid>.zip` using the user's JWT.
4. Call the Edge Function:

```json
{
  "action": "commit_snapshot",
  "device_id": "server-device-uuid",
  "snapshot_id": "snapshot-uuid",
  "title_id": "0100000000010000",
  "save_data_id": "0000000000000001",
  "profile_id": "switch-profile-identifier",
  "parent_snapshot_id": null,
  "archive_sha256": "64-lowercase-hex-characters",
  "manifest": {},
  "byte_size": 12345
}
```

A successful response advances the head. HTTP 409 with `snapshot_parent_mismatch` means another device has advanced it; fetch the head again and preserve both versions rather than overwriting either.

## Safety model

- Every request requires a valid Supabase user JWT.
- The function derives the owner UUID from the verified JWT; it does not accept an owner ID from the client.
- The service-role key is read only from the Edge Function's server-side environment.
- Device ownership and revocation are checked before a snapshot is published.
- Snapshot object paths are derived server-side from the authenticated user and snapshot UUID.
- The SQL commit uses compare-and-swap semantics against the expected parent snapshot.
- Storage is private and its object policies are scoped to the first path segment (the authenticated user UUID).
- The archive format must contain only the selected save directory; do not include firmware, keys, emulator configuration, caches, or ROMs.

## Current implementation boundary

The backend endpoint, metadata schema, private bucket, optimistic head commit, Swift HTTP transport, email OTP sign-in, Keychain session storage, and a Save Sync settings screen with device registration are present. Supabase Auth email delivery must be configured for real users (the default SMTP service may be restricted).

The desktop .NET HTTP transport is also present in `src/Ryujinx/SaveSync`, but desktop authentication/UI and Ryujinx save-folder discovery are not wired up. ZIP creation/extraction, checksum-verified restore integration, rollback-safe directory swap, emulator lifecycle hooks, and end-to-end testing remain outstanding. Device registration does not yet mean that game saves synchronize automatically. Do not describe synchronization as automatic until those pieces are complete.
