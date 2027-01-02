# Agent Harness Desktop

Agent Harness helps you split work into assignments, review each worker's changes, and keep the evidence for a decision alongside the task. You can start with a folder and a local task board. Model use is optional.

[Downloads and checksums](https://github.com/RakkenTi/agent-harness/releases/latest) · [Installation and recovery](docs/install.md) · [Build and test](docs/build.md) · [Adapter contract](docs/adapters.md)

## Choose a desktop

| System | Package | What you can use |
| --- | --- | --- |
| Windows x64 | Current-user setup | Full supervisor with Git worktrees, scheduling, worker controls, side chats, activity, diagnostics, verification, terminal, tray and optional local integrations |
| Fedora 45 x86_64 | RPM | Portable desktop with project conversations, notes, task boards, library, project knowledge, checks and review of proposed text edits |
| Ubuntu 24.04 amd64 | DEB | Portable desktop with the same review workflow and Linux desktop integrations |
| macOS on Apple silicon | App archive | Portable desktop with the same local project and text review workflow. Some Linux-specific providers, notifications and helpers are unavailable. |

The portable desktop can coordinate up to eight independent text assignments. Windows has additional controls for scheduling, running tools and isolating worker edits. See **Desktop capabilities** or the relevant settings page for the features available on the current host.

## Try it without a model

1. Open a disposable project folder and check its path. Start with read access.
2. Open **Task board**. Add two tasks with owners and acceptance criteria. Inspect the second and add the first as a prerequisite.
3. Move both to review. Save a note on the second, reopen the board and confirm that the note returned.
4. Approve the first task, then the second. Reopen just the second with feedback. The first should stay complete.

On Windows, inspect an assignment in **Activity** and use **Ask in side chat** for a local status check. Use **Verification** for technical evidence. A successful check and your approval are recorded separately.

## Use the six creative tools

For optional online work, go to **Settings → Plugins → Creative tools**. Choose **Suno**, **ElevenLabs** or **Meshy** under **Creative accounts** and sign in through your browser. Review the requested permissions and any estimate before approving creation. The [account guide](docs/creative-accounts.md) explains what each service can do, how to disconnect and when to use the separate API key helpers.

The app prepares all six tools locally on first launch or upgrade. Open **Settings → Plugins** to use Studio or Game Wiki, set up Blender or Godot, or open ElevenLabs or Meshy. Editor add-ons still need installation and activation in their editor. Paid generation requires separate approval. Disabled or removed tools stay off. See the [tool guides](companions/README.md).

Ask “What can you do with the Godot plugin?” to check what the desktop can tell you locally. A verified installation alone cannot establish that an editor or provider is connected. No account, network request or generation is needed for this status check.

Try “Set up Godot and Blender for this project, repair any broken integrations and verify they work.” Review the proposed steps before applying changes. The [chat setup guide](docs/plugin-setup-in-chat.md) covers connection checks, local task lookups and access limits. See the [portable guide](docs/portable-plugin-setup.md) for Linux and macOS.

## Work with Roblox Studio on Windows

Open a trusted Roblox project, choose **Roblox Studio controls** and select the correct Studio window. You can inspect the hierarchy, review Luau and scene changes, work with Rojo, and debug a local simulation. The optional Studio plugin runs multiplayer playtests on unpublished copies. A local example and a four-player test are included.

[Get started with Roblox](docs/roblox.md) · [Multiplayer testing](docs/roblox-playtest.md) · [Rojo](docs/roblox-rojo.md) · [Art and media](docs/roblox-creative.md) · [Team preset](docs/roblox-team.md) · [Open Cloud](docs/roblox-cloud.md)

## Before running a worker

* Install and sign in to a compatible local Codex CLI for account-backed requests. Availability depends on the CLI, your account and the requested capability. No model, account, API credit or subscription is included.
* Review **Model providers** before enabling alternatives. A routing preference does not grant permission to share text, authorize a charge or prove remaining credit. Unconfirmed costs keep their reservations. The shared budget view shows where those holds came from.
* Trust only projects whose code you are willing to run. Project checks and local programs can use your operating-system permissions. A read-only model request may still be able to read files outside the project. Check the task, allowed paths, provider and relevant inputs before sending.
* Save or commit existing work first. The Windows editing workflow can initialize Git, commit verified changes and deliver to a configured branch when permitted. Check your Git name, email, branch and remote before granting access. Use a project-specific identity if needed. Publishing requires separate approval.
* Add-ons and remote collaboration require their own setup and permissions. This distribution includes no hosted service, private project data, external editor installation or paid media account.

## Release policy

Open **Provider usage** to connect accounts, refresh usage or inspect task restrictions. ChatGPT and Antigravity use the shared Codex and Antigravity CLI sessions. Disconnecting signs out other apps using that CLI. For API accounts, Disconnect removes the saved key on this device only. DeepSeek balance lookup requires a separate opt-in. The last successful connection time is remembered on this device. Refresh to verify current access and usage. Saved timestamps never grant task permissions. Antigravity can show reported limits but cannot guarantee subscription-only billing for tasks.

Version 1.0.7 uses the existing 1.0.x profile. Windows users on the official 1.0.2 through 1.0.6 builds can choose **Settings → App updates → Check now**. Automatic updates use a signed catalog and wait until the app is idle. Earlier versions need a one-time manual upgrade. Back up your closed profile before upgrading. Existing preferences carry over.

The [installation guide](docs/install.md) covers verification and recovery. Manual downloads include SHA-256 checksums and have no publisher code signature. The Apple silicon bundle has an ad hoc signature and is unnotarized. Linux and macOS use manual upgrades. Keep the operating system's trust settings in place.

Original project code is available under the [MIT License](LICENSE). The separate [Blender extension](companions/blender-live/) uses GPL-3.0-or-later. Dependencies retain their own [licenses and notices](THIRD-PARTY-NOTICES.txt).
