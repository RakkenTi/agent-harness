# Manage plugins in chat

In the main chat, name an integration and an action. Try one of these requests.

- “Set up Godot and Blender for this project, repair any broken integrations and verify they work.”
- “Check the status of the Blender plugin.”
- “Enable Asset inventory.”
- “Verify Roblox Studio, Rojo and Open Cloud.”

The composer offers **Review plugin setup** for recognized requests. On Linux and macOS, use that button for a local review. The ordinary notebook action still saves a note. No model or chat provider receives the setup request through this workflow. Ordinary questions such as “How do I use Blender?” still follow the usual chat path.

The local card separates installation, enablement, configuration, connection and verification. Read-only checks inspect metadata where possible. A live check or change may need approval, a trusted project or an installed editor. Review the proposed steps before continuing. If more than one plugin needs a change, the app refreshes the remaining proposals after each action. Dismiss the card to discard unused approvals. An expired plan needs a fresh review.

Use Settings for manual steps such as selecting an editor or entering credentials. Keep keys and passwords out of chat. Setup does not authorize paid generation or publication. Available tools, settings and checks depend on the platform and project. A disabled plugin can need a separate enable request. Never assume an existing customized installation was repaired without checking the result.

## Check an account on Windows

“Verify ElevenLabs, read only” checks the local packages and runtime with the helper closed. To open a helper, try “Verify ElevenLabs” or “Repair Meshy” in work mode. Review the local launch in the setup card. If files are missing, repair restores the shared packages first. Review a new verification when ready. Disabled tools stay disabled.

Approving the launch starts the same verified helper as **Settings → Plugins**. The chat card confirms process startup only. The helper starts offline and receives no chat, project or key. If you already have the window open, use it directly.

- In [Voice Studio](../companions/voice-studio/VOICE_WINDOW.md), choose **Voices & balance → Check balance online**.
- In [Meshy](../companions/meshy-prototypes/README.md#desktop-companion), choose **Save balance & prices** and select a private folder. The helper saves a balance snapshot with a local price table.

Only enter a restricted key in the helper’s masked prompt. Cancel to stay offline. The helper keeps the key for that operation only. Read the result in its window. If it reports HTTP 401 or 403, check the account, key and read permissions. Retry only the balance check in the same window. A balance check never submits a generation job. Chat cannot see the result or confirm spending permissions.

“Verify Open Cloud” shows local development and release bindings separately. Use **Open Cloud** to set up an unbound environment or approve **Check destination** for a current one. For a stale binding or a rejected key, check pending operations in Creator Dashboard before using **Manage local key**. See [Open Cloud](roblox-cloud.md) for recovery and separate destination approvals.

## Ask for a live task list on Windows

For a trusted project with a matching, enabled adapter and connector, open **Connector** and select **Review read-only task access**. Review the project and source before approving. If the full connection is already active, it can supply this read without a second grant.

Send a single question in the main chat using Automatic or Solo, with no attachments, assignments or worker targets. Try “Get all my connector tasks” or “Retrieve my outstanding connector tasks.” The desktop asks the connector directly and filters outstanding tasks locally. This lookup starts no model workers. It does not sync in the background, change tasks or grant delivery access.

The local chat keeps the question, totals and up to 250 task titles with their IDs, states and priorities. It excludes descriptions and assignees. Lookup messages stay out of automatic model history. A **Blocked** reply means the app could not obtain an authorized result. Review the indicated settings or sign-in, then send a fresh request. Keep credentials out of chat.

Use **Revoke task list access** to withdraw the grant, even if the connector is paused. A previously approved **Full connection** has separate permissions and must be revoked separately. Other connector reads, such as the queue or library, require a full connection.
