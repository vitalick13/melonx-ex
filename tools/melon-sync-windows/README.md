# Melon Sync — Windows companion

A standalone Windows tray application for the MeloNX/Ryujinx save-sync backend.

## Authentication

- Sign in with an existing email/password account.
- Create a new email/password account from the app.
- The active refresh token is stored in Windows Credential Manager.
- Passwordless / magic-link login is intentionally not supported by the Windows companion.

For registration to work immediately with no email confirmation step, disable Confirm Email in the Supabase Auth settings for the MeloNX project. The Windows app itself has no email-link or verification-code flow.

## First-run configuration

The only path the user needs to select is the Ryujinx data directory (the folder containing \`bis\` and \`system\`; for a portable install, select the folder containing \`portable\`).

Melon Sync reads:

- \`bis/system/save/8000000000000000/0/imkvdb.arc\` to map Title IDs, save IDs, and account profile IDs.
- \`system/Profiles.json\` to display profile names.
- \`games/<title-id>/gui/metadata.json\` to display the game title when Ryujinx has cached it.
- \`bis/user/save/<save-data-id>\` as the local save root.

The app automatically lists discovered game/profile save entries. Select the game from the list; Title ID, SaveDataId, and Profile ID are filled internally. No manual IDs or per-game save-folder selection are required.

The companion attempts to locate \`Ryujinx.exe\` in the selected data folder, common Windows installation directories, or PATH. It launches Ryujinx itself so it can complete a cloud pull before the emulator opens the save and upload only after the process exits.

A game that has never been launched in Ryujinx has no save entry yet and will appear after it has been run and the list is refreshed.

## Tray behavior

- Closing the window hides it in the tray.
- **Open Melon Sync** restores and focuses the window.
- **Check and launch Ryujinx** restores the window and starts the sync/launch flow.
- **Exit** terminates the companion process. If the companion is exited while Ryujinx is still running, the post-game cloud upload will not run; Ryujinx itself is not killed.

## Build on Windows

Install the stable Rust toolchain (rustup), then run from this directory:

\`\`\`powershell
cargo build --release
\`\`\`

The executable is written to \`target/release/melon-sync.exe\`.

## iOS IPA

The repository has a separate GitHub Actions workflow at \`.github/workflows/melonnx-ipa.yml\`. It builds an unsigned iOS IPA on a macOS/Xcode runner. The IPA must be signed by the user's sideloading tool before installation.

## Security and sync behavior

- The app embeds only the Supabase publishable key, never a service-role key.
- Save archives are user-scoped and validated before restore.
- Conflicts block automatic overwrite; local saves are preserved.
- The Windows companion selects one discovered game/profile save entry for each sync session.
