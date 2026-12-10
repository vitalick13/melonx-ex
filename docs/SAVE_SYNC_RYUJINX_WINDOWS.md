# Ryujinx Windows integration guide

This document describes how the desktop Ryujinx client joins the same save-sync account and snapshot history as MeloNX. The cloud protocol is shared; the desktop client must not create a second bucket, schema, or independent version model.

## Current implementation status

The `feature/rust-save-sync-companion` branch contains the end-to-end desktop companion implementation:

- `tools/melon-sync-windows/`: Windows tray app with email/password sign-in, refresh-token storage in Windows Credential Manager, game/profile save discovery, a Ryujinx data-folder picker, and a manual `Ryujinx.exe` picker.
- `src/Ryujinx/SaveSync/`: authenticated HTTP transport and verified ZIP archive handling shared with the Supabase backend.
- `src/MeloNX/MeloNX/App/Core/SaveSync/`: iOS manifest, inventory, Keychain-backed email/password auth, cloud transport, and save-folder selection.
- `supabase/functions/save-sync/index.ts` and `supabase/schema/save-sync.sql`: authenticated API, private Storage handling, and optimistic concurrency checks.

The Windows companion performs a cloud pull before launching Ryujinx and uploads a new snapshot after Ryujinx exits. Account saves and device-type saves are discovered from the Ryujinx save index. Remaining validation: run the companion against real Ryujinx data for several games (including Animal Crossing), verify the Windows release build, and exercise cloud-conflict/restore rollback scenarios end to end.

## 1. Add the transport to the desktop project

The transport and archive files live under `src/Ryujinx/SaveSync`. The desktop project is `.NET 8` and uses SDK-style project inclusion, so files in that folder are compiled automatically; no project-file entry or extra NuGet package is required.

Create one `HttpClient` for the application lifetime. After login, create a `SaveSyncCloudClient` using:

- Project URL: `https://egouusprtqrbdjobunrg.supabase.co`
- Publishable/anon key: the public client key configured for this project (safe to ship in the app; never use the service-role key).
- Current user's access token: a short-lived JWT returned by Supabase Auth.

Example:

```csharp
var cloud = new SaveSyncCloudClient(
    sharedHttpClient,
    new Uri("https://egouusprtqrbdjobunrg.supabase.co"),
    SaveSyncConfiguration.PublishableKey,
    session.AccessToken);
```

The token must be refreshed before it expires. Do not persist the access token in plain text or put a service-role key in the desktop executable. On Windows, store the refresh token using DPAPI/Windows Credential Manager; keep the in-memory access token short-lived. The iOS client uses Keychain for the equivalent role.

## 2. Add account UI to Ryujinx

Ryujinx uses Avalonia XAML and MVVM:

- Add a `SaveSyncSettingsView.axaml` and code-behind under `src/Ryujinx/UI/Views/Settings/`.
- Add a matching `SaveSyncSettingsViewModel.cs` under `src/Ryujinx/UI/ViewModels/`.
- Register the view in the existing settings window/tab navigation (inspect the current settings host rather than creating a separate window).
- Provide email OTP sign-in, code confirmation, account/device status, sign-out, and a per-game sync toggle.
- Use the existing settings/config persistence conventions for non-secret preferences. Store refresh credentials separately using Windows protected storage.

The device should register once per installation using a stable random device key. Call `RegisterDeviceAsync(deviceKey, "windows", Environment.MachineName)`; persist the returned server device UUID. Do not generate a new device key on every launch.

## 3. Identify the correct save directory and account

Do not guess a save folder from a title ID alone. Ryujinx owns the virtual filesystem and LibHac save-data layer. Resolve the save for the currently selected Switch profile through the same filesystem/profile APIs used by the existing Save Data Manager.

For each game/profile pair, obtain:

- `title_id`: the game's 16-character hexadecimal Title ID.
- `save_data_id`: the exact 16-character SaveDataId for that profile/game save.
- `profile_id`: the selected Ryujinx user/profile UUID.

The save-sync identity is the tuple `(title_id, save_data_id, profile_id)`. Do not substitute the Windows username, Ryujinx profile display name, or game name. If the selected user has no save yet, do not invent a save ID; allow Ryujinx to create it first, then register it.

For a first implementation, reuse the existing user-save directory resolution in Ryujinx's save manager and snapshot only the resolved user-save directory. Never include NAND, system saves, firmware, keys, ROMs, shader caches, mods, or emulator settings.

## 4. Implement safe pre-launch pull

The hook belongs in the desktop game-launch path, before the game host starts and before the save is mounted for active emulation.

1. Resolve title ID, selected profile, save ID, and local save directory.
2. Ask the cloud for the current head using `GetHeadAsync(titleId, saveDataId, profileId)`.
3. Compare the remote snapshot with the last acknowledged local snapshot ID/digest.
4. If the cloud has a newer snapshot and the local save has no uncommitted changes, download the ZIP to a temporary file.
5. Verify the archive SHA-256 against the snapshot metadata.
6. Call `SaveSyncArchive.ExtractAndVerifyAsync(archivePath, stagingDirectory, manifest)`.
7. Move the current save directory to a timestamped backup, rename the verified staging directory into place, and roll back the rename if installation fails.
8. Only after the restore succeeds may the emulator start.

If local and cloud have diverged, do not overwrite either side. Keep both versions and surface a conflict choice in the UI. Never restore while a game is running.

## 5. Implement post-exit push

The hook belongs after the emulation host has fully stopped and released the save filesystem.

1. Wait until the game process/host has stopped and all save writes are flushed.
2. Build the manifest inventory from the resolved save root. Record each relative path, byte size, and SHA-256; reject links/reparse points and paths outside the root.
3. Create a snapshot UUID and a ZIP with `SaveSyncArchive.CreateAsync(saveRoot, archivePath)`.
4. Read the current cloud head again immediately before commit. Use that snapshot UUID as `parent_snapshot_id`.
5. Upload the archive to the private Storage bucket.
6. Commit the manifest, archive digest, byte size, device ID, and parent snapshot ID.
7. If the server returns HTTP 409, keep the local archive as a recoverable branch and show a conflict; do not retry by silently changing the parent.

The server uses optimistic concurrency. This is intentional: it prevents a PC and phone that played offline from silently overwriting one another.

## 6. Hook locations in this Ryujinx tree

The iOS lifecycle is visible in `src/MeloNX/MeloNX/App/Views/Main/Emulation/EmulationView/EmulationView.swift`: its `stop()` method calls `stop_emulation()` and `ryujinx.stop()`. The cloud upload must run only after the native emulator has stopped and flushed data.

For desktop Ryujinx, inspect the launch/stop flow in:

- `src/Ryujinx/UI/ViewModels/MainWindowViewModel.cs` — game selection and launch orchestration.
- `src/Ryujinx/AppHost.cs` — running game host and stop/dispose lifecycle.
- The existing user-save manager — source of truth for profile-specific save-data resolution.

Do not put cloud networking in the render loop. Keep it in an async orchestration service owned by the main window/application lifetime. The launch command should await pre-launch sync before creating/starting `AppHost`; the stop/dispose completion should trigger post-exit sync without blocking the UI thread.

## 7. Manual test sequence before enabling automatic sync

1. Use a disposable test game/profile and make a local backup.
2. Sign in to the same Supabase account on both devices.
3. Upload from one device; verify the other can see the same cloud head.
4. Download to a staging directory and verify every file digest.
5. Test rollback by forcing a staging validation failure; the live save must remain unchanged.
6. Play on PC, exit normally, and verify a new snapshot is committed.
7. Play on iPhone, exit normally, and verify the PC sees that snapshot before launch.
8. Simulate both devices going offline and making changes; verify the second commit produces a conflict and neither version is deleted.

Until these tests pass, keep automatic restore disabled by default and expose only explicit/manual operations. The archive helper is a building block, not proof that the full desktop integration is complete.
