# Review plugin requests on Linux and macOS

In a project chat or the local notebook, type a request such as **Set up Godot and Blender for this project, repair any broken integrations and verify they work.** Select **Review plugin setup**. The desktop keeps your draft and displays a local plan for each integration. It sends only the selected plugin, operation and scope to the setup service. No model, provider account or paid request is needed.

1. Review the actions, status and affected scope. **Read only** limits the review to local checks. A normal verification can also offer an optional background editor check.
2. Choose one action at a time. Review any native confirmation before accepting it. Closing a confirmation leaves that action unapproved. A change can affect other pending plans, so review the refreshed choices.
3. Select **Verify again** after making changes. Check the summary carefully. A verified package can still require editor activation or account setup.
4. **Dismiss** clears remaining approvals. Switching chats cancels pending plans. A ticket expires after five minutes and can be used only once. If the app loses contact during an operation, inspect the current state before retrying.

**Save note** and its keyboard shortcut still save an ordinary local note. A setup request flagged for private values cannot be saved this way. Keep passwords and keys out of chat. Use the tool’s own secure prompts. Review plugin setup outside an active Hub assignment.

## What each action can do

| Request | Local action and remaining checks |
| --- | --- |
| **Set up Blender** or **Configure Godot** | Opens the same setup tool as **Settings → Plugins**. Close the editor, choose the intended Blender profile or Godot project, and inspect the proposed add-on files. Approve installation separately, then enable the add-on in the editor. Use **Verify** in that window to check the selected installation. |
| **Verify Blender** or **Verify Godot** | Checks the two bundled packages and the add-on archive’s exact member names and contents. With a recognized system editor, a separate **Run verification** prompt can test the packaged bridge in an isolated sample scene. **Check Godot, read only** limits verification to files. |
| **Set up Studio** or **Set up Game Wiki** | Offers the verified local page in your default browser. Pick files in the browser. Package verification does not establish that the browser rendered a page. |
| **Sign in to Suno**, **Configure ElevenLabs** or **Configure Meshy** | Checks local status and offers the selected [creative account](plugin-setup-in-chat.md#review-a-creative-account). Browser sign-in needs your approval in Settings. Live reads and optional creation require separate actions there. ElevenLabs and Meshy key helpers are independent choices. |
| **Repair creative tools** | Restores missing shared package folders from the app. Custom files, conflicting folders and removed packages require manual review in **Settings → Plugins**. Repair preserves launch preferences. A named editor repair can also offer its existing setup window when the bundled files are intact. |
| **Disable Blender** or **Enable Game Wiki** | Changes just this tool’s desktop launch permission across projects on this device. It leaves other tools and installed editor add-ons alone. The global creative-tools switch and packages set aside in Settings must be restored separately. |
| **Install an MCP extension** | In a project, use the signed `.ahplugin` file picker. Check the publisher fingerprint before approving. A new extension starts disabled and without grants. Update comparisons, individual grants, saved defaults and rollback remain in **Tools**. |
| **Verify the Paper Trail extension** | Replace “Paper Trail” with the installed extension’s name or ID. A local signature, compatibility and rollback check runs without starting a tool. Enabling a named extension requires publisher review. Disabling it clears its grants for the current project. Safe mode, quarantine and revocation remain in effect. |

The editor check uses fixed launch arguments and a temporary home directory. It runs only a known system installation under `/usr/bin` on Linux or a qualifying application bundle under `/Applications` on macOS. User-writable executables, custom paths and missing tools receive a local package check. The optional probe times out after 45 seconds and expects a scene report from the reviewed bridge. It leaves activation and connectivity in the user’s actual project unverified.

Linux desktop helpers use system Python and Tk. macOS uses the packaged helper. **Studio** here is the local creative workspace. Roblox Studio, Rojo and Open Cloud setup are Windows desktop features. An unavailable integration shows platform guidance and receives no executable approval ticket.
