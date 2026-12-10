# Melon Sync — Windows companion

A standalone Windows tray application for the MeloNX/Ryujinx save-sync backend.

## Authentication

- Sign in with an existing email/password account.
- Create a new email/password account from the app. If Supabase email confirmation is enabled, open the confirmation link and then sign in with the password.
- Existing passwordless MeloNX accounts can request a magic link. Copy the full link address from the email (without opening it first), paste it into the app, and verify it there.
- Refresh tokens are stored in the Windows Credential Manager.

## First-run configuration

The path and game settings panel is available before login and opens expanded by default:

- Select the local `Ryujinx.exe` file.
- Select the exact user-save folder for one game/profile.
- Enter the 16-character Title ID, SaveDataId, and profile ID.

MeloNX is the iOS app; Windows does not need a local MeloNX executable or IPA path. The Windows companion reads/writes the selected Ryujinx save folder and synchronizes it through the same cloud backend used by the iOS app.

The normal Ryujinx save root is commonly under `%APPDATA%/Ryujinx/bis/user/save`, but select only the individual game's user-save directory, not the entire NAND or emulator data directory.

The companion launches Ryujinx itself so it can complete a cloud pull before the emulator opens the save and upload only after the process exits. Starting Ryujinx independently bypasses the pre-launch pull.

## Tray behavior

- Closing the window hides it in the tray.
- **Open Melon Sync** restores and focuses the window.
- **Check and launch Ryujinx** restores the window and starts the sync/launch flow.
- **Exit** terminates the companion process. If the companion is exited while Ryujinx is still running, the post-game cloud upload will not run; Ryujinx itself is not killed.

## Build on Windows

Install the stable Rust toolchain (rustup), then run from this directory:

```powershell
cargo build --release
```

The executable is written to `target/release/melon-sync.exe`.

## iOS IPA

The repository has a separate GitHub Actions workflow at `.github/workflows/melonnx-ipa.yml`. It builds an unsigned iOS IPA on a macOS/Xcode runner. The IPA must be signed by the user's sideloading tool before installation.

## Security and sync behavior

- The app embeds only the Supabase publishable key, never a service-role key.
- Save archives are user-scoped and validated before restore.
- Conflicts block automatic overwrite; local saves are preserved.
- The initial Windows version uses one manually configured game/profile mapping. Automatic multi-game discovery is not implemented yet.
