# Voice Studio desktop companion

Open the voice and sound window from **Settings → Plugins**. The companion starts offline. Desktop releases for Windows and macOS include the runtime. Linux uses system Python with Tk.

## Review a cue offline

1. In the browser workspace, open **Voice** and select a current, unaccepted dialogue or effect cue. Choose **Prepare an ElevenLabs take → Export current cue**. Save it in a private, writable local folder. The file contains one text, the voice ID or effect duration and a request ID. Direction and the rest of the session stay in the browser.
2. In the native window choose **Open cue**. Check the entire text, voice ID or duration, model and estimated credits. Opening and reviewing a cue never connects to ElevenLabs.
3. For a previously completed cue, **Play take** checks the stored file and receipt before using local playback on Windows or macOS, or mpg123 or ffplay on Linux. **Stop** ends playback. In the browser workspace, choose **Attach take** and select the matching `take.mp3` to review, adjust, reject or accept it. Save the session and keep your recordings.

## Optional provider operations

Each online action contacts `api.elevenlabs.io` only after you enter a restricted key in the masked native prompt. Cancel the prompt to stay offline. Never enter a key into the browser, cue or session file. The key stays in process memory for one operation. No key is saved by the companion.

- **Voices & balance** can fetch available standard premade voices or a subscription snapshot. Choose **Save voice list** or **Save counts** with a new JSON filename. Import that file in the browser workspace. Balance snapshots can become stale. Account lookups do not submit cue text.
- **Check cost & review online** requires an estimate cap of 1–4000 credits. The companion checks subscription availability, disabled overages and available credits. For speech, it checks the requested premade voice and model rate. The final prompt shows the balance and a one-time phrase. Type that phrase only to permit sharing the reviewed cue and spending credits on one attempt. Cancel before confirming to avoid generation. The companion rechecks the cue and balance and rejects confirmations older than 90 seconds.
- **Prepare another take** creates a new local cue beside the original after verifying a completed take. It keeps the earlier audio, clears the estimate cap and requires fresh approval for generation. Use **Revise cue** in the browser to change the text, duration or voice first.

**The estimate cap cannot guarantee the final debit.** Check current provider pricing, rights, privacy terms and key quota. A balance check cannot reserve credits against other applications. ElevenLabs may retain submitted data. Leave generation offline if you require a binding quote. See the [companion guide](README.md#optional-elevenlabs-companion) for supported models, rate assumptions and links to provider documentation.

## Recovery

Each attempt creates a new `take-…` directory beside the cue. Keep its `attempt.json`, `receipt.json` and `take.mp3` together. If a request is interrupted or an output is missing or changed, inspect provider history before considering another attempt. Charges may already have occurred. The companion does not retry. A new export, moving the cue or deleting the attempt folder can bypass this local duplicate check. File digests detect changes and do not establish authorship. Open only trusted files.

## Companion integration

Use a dedicated Python process with Tk on the main thread. Invoke `python -I -B -S` with the absolute path to `voice_window.py`, or load the module by file path and call its parameterless `main()` in that process. It owns its Tk root, blocks until closed and imports its adjacent adapter directly. Do not pass keys, cue paths or generation flags. The window only opens files chosen in its own picker.
