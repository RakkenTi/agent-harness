# Creative accounts

Use **Settings → Plugins → Creative tools** on Windows, Linux or macOS. The six bundled tools work independently of these browser sessions. The app starts signed out and makes no account request just because you open Settings.

1. Select **Suno**, **ElevenLabs** or **Meshy**. Use the default ElevenLabs region for a standard account. If your workspace uses isolated data residency, choose its EU, India or Singapore region first.
2. Leave creation unchecked to inspect the available reads. Select the creation option before connecting only if you want the corresponding generation controls. Meshy can grant wider access than the app uses.
3. Choose **Sign in with browser**. Confirm the provider, account, workspace and permissions in your normal browser. Return to the app when it finishes. Cancel if anything is unexpected. Keep passwords, codes and keys out of chat.
4. Choose a specific read or estimate. The desktop shows only operations it recognizes from the signed-in service. **Check status** reads the local session. **Verify access** checks the remote tool inventory again. An unverified or expired session cannot submit work.
5. To switch accounts, regions or permissions, disconnect first and sign in again. Disconnect clears local access and requests revocation for the active token. Use the provider's connected-app settings to remove a continuing grant or if revocation was unavailable.

You can also ask “Is Suno connected?” or “Set up ElevenLabs.” Local account questions use the desktop's last status. Chat can direct you to account controls. It cannot read your balances or media, enter credentials, click approvals or initiate a purchase.

## Available actions

| Service | Reads on request | Optional creation |
| --- | --- | --- |
| [Suno](https://help.suno.com/en/articles/14551361) | Song credits when reported, up to ten recent songs and individual song pages in your browser | One simple original description, instrumental or with vocals. One request makes two songs. |
| [ElevenLabs](https://elevenlabs.io/docs/eleven-api/resources/mcp-server) | Available voices. The supported server tools do not provide a general credit balance. | One speech take with a supported stock or public library voice using `eleven_v4`. Review the resulting flow in your workspace. |
| [Meshy](https://docs.meshy.ai/en/api/remote-mcp) | Credit balance and recent task status | One untextured `meshy-t3` prototype from a description. Review the task in your account. |

Each operation depends on the provider's current tools, granted scopes and account eligibility. The app does not download media, import project files or send your chat when you connect. A song page may require sign-in in the browser. Use the provider workspace to review generated results. A submission receipt means the service accepted the request. Rendering may still be in progress.

## Before spending credits

- **Suno** requires a fresh song-credit balance. The [published standard estimate](https://help.suno.com/en/articles/13924481) is ten credits for two songs. The desktop checks the balance again before approval and blocks submission if the amount changed, is insufficient or cannot be confirmed. The description is sent only after approval.
- **ElevenLabs** sends the text and selected voice for a cost estimate when requested. **Meshy** asks for a one-model plan or a named model price if the service offers only a price table. No prompt is needed for that price check. Set a limit for this request in provider credits. Estimates expire after two minutes. Changes require a new estimate. The desktop checks the price again before asking you to approve.
- The native dialog reviews the request and the expected charge. Cancel if the content or cost differs from what you intended. The limit applies to the estimate. Providers determine the actual charge. Account controls and existing API key budgets remain separate. There is no transfer of credit between services.
- Each approval is for a single request. The app never automatically retries an uncertain creation or switches credentials. Check your provider account and balance first if a response is interrupted or the result is unclear.

## API keys and troubleshooting

For a direct key, choose the separate local **ElevenLabs** or **Meshy** helper. Its existing credential handling, limits and approvals apply. Restrictions on a key may prevent particular operations. The helper cannot use a browser grant, and signing in does not replace a saved key. Suno supports account sign-in here.

The desktop uses the official remote MCP services and a [public client description](https://rakkenti.github.io/agent-harness/oauth/client.json). The system browser returns to a temporary loopback listener on `127.0.0.1:49473` on the same device. Leave that local port available. Do not forward the port or share a callback URL. If the browser times out, close that sign-in tab, cancel in Settings and try again. If the provider refuses the client or offers incompatible tools, review the provider's supported clients and permissions. There is no alternate login endpoint or automatic change of region.

Access tokens stay in the native app's memory for up to an hour, subject to provider expiry. They are excluded from prompts, project files, logs and settings. Tool availability becomes unverified after five minutes. Use **Verify access** to refresh it. Fully quitting or restarting clears the local session. Closing to the tray can leave it running. A browser may keep its own sign-in. On shared computers, disconnect and check the browser's account as well.
