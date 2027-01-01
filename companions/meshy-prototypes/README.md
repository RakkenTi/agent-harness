# Meshy prototypes

Open `index.html` locally in a current browser. Keep the sibling `studio` directory in place for its GLB reader and viewport. This optional workbench uses local files only. It has no sign-in, network client, account discovery or generation button.

## Try a batch

1. Describe one original prototype. Select a smart topology geometry model, topology and face target. Choose **Add to batch**, inspect the request and check **Include this draft**.
2. Set Meshy credit limits per prototype and across the batch, plus an optional reserve. Both limits start at zero. **Import prices** accepts a local JSON copy of Meshy’s hosted `get_balance` structured result. For a synthetic exercise, save the following test data in a JSON file. These numbers are arbitrary and do not represent live prices.

   ```json
   {"balance":100,"prices":{"geometry":{"meshy-t3":10}}}
   ```

3. Set both limits to 10 to try exporting a proposal for one `meshy-t3` draft. Raise the reserve above 90 and verify export becomes unavailable. Only the exact named model's price is used. Missing prices and unknown balances block proposal export.
4. **Save batch** preserves drafts, credit limits, request IDs, imported task states and recorded feedback. **Open batch** clears inclusion decisions and the price snapshot. Keep your saved JSON private. Prompts and notes are plain text. Never add credentials.

## Review an existing result

Use **Import task snapshot** to attach a local `text_to_3d_preview` create receipt or a hosted `get_task` structured result. Select the JSON object itself, outside any tool envelope. A first task snapshot needs a matching prompt and model. A bare create receipt has only `task_id`, `task_type` and `status`, so check the ID yourself before confirming. A linked task stays outside new proposals, including on `RESULT_UNKNOWN`. Resolve uncertainty against that same task ID. Avoid resubmission. The workbench ignores signed URLs and stores only task ID, status and reported progress.

For a successful task, choose a self-contained GLB up to 12 MiB. Drag to orbit or use the arrow keys, +, − and Home. The viewer supports Studio's rigid, uncompressed geometry subset. The triangle count can differ from a quad target. Record feedback, then save the batch. Reopen the same GLB after a restart. SHA-256 checks file identity, while the association with a provider task remains user-confirmed. The batch excludes model bytes and local paths.

## Spending boundary

The browser exports `meshy-proposal/1` with stable request IDs, reviewed text and geometry parameters, estimated credits, planning limits, `authorization: false` and `permittedSpend: 0`. Opening, inspecting, revising and exporting cannot spend credits. An imported snapshot cannot establish identity, freshness or available funds. Save the batch separately so that later task receipts can match their original request IDs.

## Desktop companion

Open the Meshy window from **Settings → Plugins**. For source use, keep `mesh_window.py` beside `adapter.py` and start it with `python -I -B -S mesh_window.py` using Python 3.11 or later with Tk. The desktop and terminal companions share a local credit ledger. The browser has no access to either one's API key.

1. In the browser, **Save batch** and **Export proposal**. In the companion, choose **Open proposal** and select an item. Check its exact prompt, request ID, model, face target, estimated credits, reserve and existing holds. This is offline. Reopen a changed proposal to refresh it.
2. **Save balance & prices** is optional and works before a proposal is loaded. Select a private local folder and provide a key to request a balance snapshot. Use **Import prices** in the browser. Prices come from the adapter's local table.
3. **Review paid submission** is only for a purchase you intend to make. Check the pricing and dedicated key cap described below. Enter both independent limits, review the single request, type the displayed approval and supply the key in the masked field. Cancel to stay offline. The window resets limits when switching jobs or completing an action.
4. **Check status** retrieves one receipt. For an uncertain submission it asks for an existing task ID to reconcile. **Retrieve GLB** checks the task once and downloads a successful result. Each action asks for a private local output folder and a key. The companion never stores keys, starts automatic polling or opens downloaded models. Use **Import task snapshot** and **Open local GLB** on the matching browser draft.

## Optional terminal adapter

Use Python 3.11+ in a private local folder. No installation or browser connection is required. These two commands are offline.

```powershell
python -I -B adapter.py inspect meshy-proposal.json
python -I -B adapter.py ledger
```

The first command shows the exact [Text to 3D v2](https://docs.meshy.ai/en/api/v2/text-to-3d) body for each numbered item. Only one untextured GLB request can be submitted at a time. The adapter checks local estimates against the [public mesh-only price table](https://docs.meshy.ai/en/api/pricing), currently 10 credits for `meshy-t3` and 5 each for `meshy-t2.5` and `meshy-t2`. Check the current price before approving. Older `meshy-t3-preview` drafts remain available offline. Create a fresh draft to change models.

**Online commands are optional.** They require an interactive terminal and prompt privately for an API key on each invocation. Never paste a key into the browser, a prompt, a file or the command line. For any purchase use a dedicated, unused [monthly capped key](https://docs.meshy.ai/en/api/authentication) with at most the approved job cost available. If you cannot confirm its cap or the current price, stay offline. The [balance endpoint](https://docs.meshy.ai/en/api/v2/balance) does not expose remaining key allowance. There is no API guarantee of a per-call price or shared-account reserve.

* `python -I -B adapter.py balance --online` saves a snapshot for **Import prices**. Balance comes from the account and prices come from the local table.
* **Paid example** for one T3 item with a 10-credit cumulative limit on a new ledger: `python -I -B adapter.py submit meshy-proposal.json --item 1 --job-credits 10 --total-credits 10 --online`. Review exactly what will be sent, then type the displayed approval only if authorized to share that prompt and spend those credits. The adapter sends that item's prompt and geometry settings to Meshy. All other drafts, notes and project files stay local.
* `python -I -B adapter.py status meshy-proposal.json --item 1 --online` checks one [task](https://docs.meshy.ai/en/api/v2/tasks) and saves an importable receipt. No polling loop runs. Choose **Import task snapshot** on the original draft and verify both IDs.
* Replace `status` with `download` for a successful task. This checks status again and downloads a bounded GLB from `assets.meshy.ai` without API credentials or redirects. Signed links stay in memory. Choose **Open local GLB** to inspect it. Files use fresh names in the working directory.

The job and cumulative limits both default to zero. The adapter reserves credits before sending in `~/.agent-harness-meshy/reservations.sqlite`, shared by concurrent local processes. The ledger records IDs, a prompt-and-settings digest and credit counts. Holds count against every future cumulative limit on this profile, even after refunds. Unconfirmed debits also reduce the usable balance. Other devices and applications have separate state. Keep the ledger private and backed up.

The desktop and terminal confirmations expire after 90 seconds, including the balance check. A changed proposal, a backward clock jump or a long sleep requires another review. The companion reopens the proposal after approval and again after checking the balance, before reserving any credits. A success receipt without 100% progress cannot settle a pending charge.

If submission is interrupted, check **ledger** before taking further action. Never resubmit to resolve uncertainty. For an unlinked hold, check Meshy's task history and append `--recover-task TASK_UUID` to the status command. Only a matching provider input can restore the link. A missing or unverifiable result keeps its reservation. No command automatically releases a hold or retries a purchase.
