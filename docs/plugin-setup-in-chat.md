# Manage plugins in chat

In the main chat, name an integration and an action. Try one of these requests.

- “Set up Godot and Blender for this project, repair any broken integrations and verify they work.”
- “Check the status of the Blender plugin.”
- “Enable Asset inventory.”
- “Verify Roblox Studio, Rojo and Open Cloud.”

The composer offers **Review plugin setup** for recognized requests. On Linux and macOS, use that button for a local review. The ordinary notebook action still saves a note. No model or chat provider receives the setup request through this workflow. Ordinary questions such as “How do I use Blender?” still follow the usual chat path.

The local card separates installation, enablement, configuration, connection and verification. Read-only checks inspect metadata where possible. A live check or change may need approval, a trusted project or an installed editor. Review the proposed steps before continuing. If more than one plugin needs a change, the app refreshes the remaining proposals after each action. Dismiss the card to discard unused approvals. An expired plan needs a fresh review.

Use Settings for manual steps such as selecting an editor or entering credentials. Keep keys and passwords out of chat. Setup does not authorize paid generation or publication. Available tools, settings and checks depend on the platform and project. A disabled plugin can need a separate enable request. Never assume an existing customized installation was repaired without checking the result.

## Review a creative account

Try “Sign in to Suno”, “Verify ElevenLabs, read only” or “Repair ElevenLabs and Meshy”. Each named service gets its own review. A question like “Am I signed in to Suno?” checks local session status and the last verified actions. It makes no live account or model request. Account details, balances and library items stay out of chat. A local file repair can require its own approval and leaves disabled tools disabled.

Select **Review Suno account**, **Review ElevenLabs account** or **Review Meshy account** to open **Settings → Plugins → Creative tools**. Choose **Sign in with browser** and review the service’s permissions there. Select your ElevenLabs workspace region first, if applicable. Browser sessions are optional and independent of the local helpers. Check the session with **Check status** or request a live check with **Verify access**. Use **Disconnect** to end a session. If the sign-in grant needs revocation, review access in the service’s account settings.

Only actions verified for your session are available. Checking a balance, showing voices, browsing songs and listing recent tasks each require a separate selection. Creating content requires opting in during sign-in. When supported, Suno can offer an original music request after a balance check. ElevenLabs can offer one speech take and Meshy can offer one untextured 3D prototype. For speech or a prototype, enter a credit limit and request a fresh estimate. An estimate can send input to the service. Leave private information out. Review the estimate and approve generation separately. Chat never submits these requests or switches to a key helper.

### Use an optional local key helper

For ElevenLabs or Meshy, expand **Use an API key** in the selected account panel and choose its separate helper. Review the launch. The helper receives no chat, project or browser session.

- In [Voice Studio](../companions/voice-studio/VOICE_WINDOW.md), choose **Voices & balance → Check balance online**.
- In [Meshy](../companions/meshy-prototypes/README.md#desktop-companion), choose **Save balance & prices** and select a private folder. The helper saves a balance snapshot with a local price table.

Only enter a restricted key in the helper’s masked prompt. Cancel to stay offline. The helper keeps the key for that operation only. Read the result in its window. If it reports HTTP 401 or 403, check the account, key and read permissions. Retry only the balance check in the same window. A balance check never submits a generation job. Chat cannot see the result or confirm spending permissions.

## Check Open Cloud on Windows

“Verify Open Cloud” shows local development and release bindings separately. Use **Open Cloud** to set up an unbound environment or approve **Check destination** for a current one. For a stale binding or a rejected key, check pending operations in Creator Dashboard before using **Manage local key**. See [Open Cloud](roblox-cloud.md) for recovery and separate destination approvals.

## Ask for a live task list on Windows

For a trusted project with a matching, enabled adapter and connector, open **Connector** and select **Review read-only task access**. Review the project and source before approving. If the full connection is already active, it can supply this read without a second grant.

Send a single question in the main chat using Automatic or Solo, with no attachments, assignments or worker targets. Try “Get all my connector tasks” or “Retrieve my outstanding connector tasks.” The desktop asks the connector directly and filters outstanding tasks locally. This lookup starts no model workers. It does not sync in the background, change tasks or grant delivery access.

The local chat keeps the question, totals and up to 250 task titles with their IDs, states and priorities. It excludes descriptions and assignees. Lookup messages stay out of automatic model history. A **Blocked** reply means the app could not obtain an authorized result. Review the indicated settings or sign-in, then send a fresh request. Keep credentials out of chat.

Use **Revoke task list access** to withdraw the grant, even if the connector is paused. A previously approved **Full connection** has separate permissions and must be revoked separately. Other connector reads, such as the queue or library, require a full connection.
