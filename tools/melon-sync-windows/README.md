# Melon Sync — Windows companion

A standalone Windows tray application for the MeloNX/Ryujinx save-sync backend.

## Intended workflow

- Starts with Windows and stays in the system tray.
- Signs in with the same Supabase email/password account used by MeloNX. New users can register from the companion; if email confirmation is enabled in Supabase, open the confirmation link first, then sign in with the password.
- Registers this Windows installation as a sync device.
- Launches Ryujinx only after checking/downloading the cloud save.
- Waits for the launched Ryujinx process to exit, then creates and uploads a save snapshot.
- Shows upload/download status and errors in the window.

## First-run configuration

The path picker is available before login. The initial version uses an explicit save-folder mapping to avoid guessing which profile/game save Ryujinx is using:

- Path to `Ryujinx.exe`.
- Exact user-save folder for one game/profile.
- 16-character Title ID and SaveDataId.
- Ryujinx profile UUID/string (must match the profile identity used by MeloNX).

The normal Ryujinx save root is under its user NAND, commonly `%APPDATA%/Ryujinx/bis/user/save`, but individual save directories and IDs must be confirmed against the installed Ryujinx data directory. Do not select the whole NAND or emulator data directory; select only the one game's user-save directory.

The companion launches Ryujinx itself so it can complete a cloud pull before the emulator opens the save and upload only after the process exits. If Ryujinx is started independently, this ordering cannot be guaranteed.

## Build on Windows

Install the stable Rust toolchain (rustup), then run from this directory:

```powershell
cargo build --release
```

The executable is written to `target/release/melon-sync.exe`.

## Security

- Supabase publishable key is public client configuration, not a service-role key.
- Refresh tokens are stored using the Windows credential store via the `keyring` crate.
- Save archives are private, user-scoped objects in the existing `melonx-save-snapshots` bucket.
- ZIP paths, symlinks, archive sizes, and per-file SHA-256 values are validated before restore.
- Conflicts block automatic restore; local saves are backed up before replacement.

## Status

This is an initial implementation. The tray actions, native path pickers, and email/password authentication are built into the Windows companion; the complete sync flow still requires an end-to-end test against a real Ryujinx installation and a MeloNX device. The first release intentionally requires an explicit one-game save mapping; automatic Ryujinx profile/save metadata discovery is a later integration step.
