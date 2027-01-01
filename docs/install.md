# Install, verify and recover

Choose a file from the [official releases](https://github.com/RakkenTi/agent-harness/releases) for your platform. Download its matching `.sha256` file. A checksum detects a mismatch with the published bytes. It cannot authenticate the publisher. If the value differs, discard that copy and check the release. Use a source build if your device requires a different trust model.

## Upgrade from 1.0.0 or 1.0.1

Save your work, fully quit the running app and back up the closed profile and your projects. Use the same desktop edition and architecture. Version 1.0.4 reuses the existing profile. Run the verified installer once on Windows, install the newer package on Linux or replace the closed application bundle on macOS. Reopen the app and check your project and permissions. Future Linux and macOS releases use the same manual steps.

## Windows x64

Run the following in PowerShell from the download directory. The two hashes should match.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\Agent-Harness-1.0.4-x64-setup.exe
Get-Content -LiteralPath .\Agent-Harness-1.0.4-x64-setup.exe.sha256
```

Use an ordinary Windows account with the [Microsoft WebView2 Evergreen Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) installed. Run the checked setup file. Choose the desktop shortcut and sign-in behavior you want. The application installs at `%LOCALAPPDATA%\Programs\Agent Harness Desktop\Agent Harness Desktop.exe`.

For Windows editing, install Git and open the project root. Before approving commits, run `git var GIT_AUTHOR_IDENT` and `git var GIT_COMMITTER_IDENT` privately in that repository. Check both identities, especially the email address. Set `user.name` and `user.email` with `git config --local` if you want the identity to apply only to this project. GitHub users can choose their [GitHub no-reply address](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference). A task board or a read-only conversation does not require a commit identity.

Use **Quit** in Settings or the tray before backing up, repairing, upgrading or removing the application. Closing a window can leave the supervisor running. Save any pending notes and edits first. Copy the complete `%LOCALAPPDATA%\dev.agentharness.universal\workspace-v1` directory to a protected backup and back up project folders separately. Keep backups private. Some locally protected data depends on the original Windows user.

For repair, quit, verify the same installer and run it again. For removal use **Installed apps**. Setup preserves the local profile. A new release should be evaluated against a separate copy of your project first.

### Update from the Windows app

Open **Settings → App updates**. The official Windows x64 build includes a verification key starting with 1.0.2. Choose **Check now** to verify the selected channel immediately. Check **Installed** and **Last verified** here. Windows Installed apps can show the original setup version after an in-app update.

* **Automatically when idle** is the default. The running app checks roughly every six hours. Before restarting it waits for quiet work, saved drafts and a responsive main window. Close detached panels if it asks you to.
* **Notify only** checks for signed releases and leaves the install decision to you.
* **Manual** waits for you to check. Choose an available release to review the notes and install.

Stay on **Stable** for ordinary releases. The app contacts the public GitHub content host for a signed catalog and any requested release image. It verifies the product, release series, channel, platform, signature, freshness, sequence and image digest. A failed check leaves the current app in place. If a catalog has expired, wait for a fresh signed catalog or use a checked installer. These signatures apply to in-app updates. Windows setup has no Authenticode publisher signature.

Keep the setup file and your backup. After a successful in-app update, use App updates for rollback while a verified previous image is available. A manual setup change can retire that rollback. A rollback keeps the compatible profile, so back up project files separately.

### Keep creative tools installed

Windows prepares the bundled tools locally on normal startup, including when the app starts in the tray. After an in-app update, preparation waits for the new version to pass its startup checks. An isolated installation check skips this step. The app preserves disabled or removed tools, modified folders and the previous version’s files.

For offline maintenance, quit the app and run the installed executable with the single argument `--install-creative-tools`. This requires an existing profile and an ordinary Windows account. It verifies the embedded tools and restores missing folders. It refuses to override a disabled or removed installation. Exit code 0 indicates success. An error leaves project permissions unchanged.

## Fedora 45 x86_64

```sh
sha256sum --check Agent-Harness-1.0.4-fc45.x86_64.rpm.sha256
sudo dnf install ./Agent-Harness-1.0.4-fc45.x86_64.rpm
```

## Ubuntu 24.04 amd64

```sh
sha256sum --check Agent-Harness-1.0.4-amd64.deb.sha256
sudo apt install ./Agent-Harness-1.0.4-amd64.deb
```

Only proceed with installation after a successful checksum check and if local policy accepts an unsigned package. Both Linux packages provide `agent-harness-desktop`. Launch it from the desktop menu as your normal account. The app requires a graphical session. Optional integrations can require a running keyring, session bus, or working user namespaces. No package repository or signing root is installed.

## macOS on Apple silicon

```sh
shasum -a 256 -c Agent-Harness-1.0.4-arm64.app.zip.sha256
```

After verification, expand the archive and move **Agent Harness Desktop.app** to Applications if your device allows it. The bundle has no Developer ID signature or notarization. macOS may refuse to launch it. Keep Gatekeeper enabled and follow [Apple's guidance](https://support.apple.com/en-us/102445). A local build is another option.

## Use and manage the plugins

1. Open **Settings → Plugins**. The app prepares all six tools from the included files on first launch or upgrade. This step runs locally without opening a tool, accessing a project or connecting to a provider. Windows and macOS include the helper runtime. On Linux, apt or dnf installs system Python and Tk along with the app.
2. Choose **Open Studio** or **Open Game Wiki** to review local files in your browser. Save exports before closing the tab.
3. For **Set up Blender** or **Set up Godot**, close the editor first. Check the target profile or project path, review the proposed changes and approve only the intended installation. Enable the add-on from Blender preferences or Godot Project Settings → Plugins.
4. Choose **Suno**, **ElevenLabs** or **Meshy** in **Creative accounts** to [sign in with your browser](creative-accounts.md). To use a separate API key, **Open ElevenLabs** or **Open Meshy** launches the local helper. Review permissions and charges before proceeding. Keep credentials out of chat and shared files.

**Check installed tools** verifies the local packages. If a folder goes missing after setup, choose **Repair creative tools**. Back up changed or conflicting folders and move them aside before repair. The app keeps disabled and removed tools off across upgrades and repairs. After reinstating removed tools, choose **Enable creative tools** to use them again. Closing running tools and removing editor add-ons are separate actions. See the [guides](../companions/README.md) for the details. The Windows [project adapter](adapters.md) picker accepts a separately reviewed local file.

## Restore a previous environment

A fresh installation uses its own data. This edition does not import other editions, share update tickets or enroll devices. Keep any earlier installation and profile until you have verified the new one. Do not point an older application at a newer database.

On Linux or macOS, quit before copying the complete application data directory for `dev.agentharness.universal`, including its `desktop` folder. Back up your project separately. Preserve ownership and file protections. If an upgrade fails, quit all instances, retain the failed profile for recovery, and restore a verified matching application and closed-profile backup together. Check the task board, notes and project permissions before starting more work.
