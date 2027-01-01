"""Optional native Voice Studio companion. No network access on launch."""
import ctypes
import hashlib
import importlib.util
import os
from pathlib import Path
from queue import Empty, Queue
import secrets
import subprocess
import sys
from threading import Thread
import tkinter as tk
from tkinter import filedialog, messagebox, simpledialog, ttk


FONT = "Segoe UI" if os.name == "nt" else "Helvetica" if sys.platform == "darwin" else "Sans"


def load_adapter():
    spec = importlib.util.spec_from_file_location("voice_adapter", Path(__file__).with_name("elevenlabs.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


api = load_adapter()


def ordinary(path):
    info = path.lstat()
    api.check(not path.is_symlink() and not getattr(info, "st_file_attributes", 0) & 0x400,
              "Choose ordinary local files without links.")
    return info.st_size


def read_record(path):
    api.check(ordinary(path) <= 4096 and path.is_file(), "Check the local receipt.")
    with path.open("rb") as stream:
        raw = stream.read(4097)
    api.check(len(raw) <= 4096)
    record = api.decode(raw)
    api.check(type(record) is dict, "Invalid receipt.")
    return record, hashlib.sha256(raw).hexdigest()


def verified_take(source, reviewed, *, for_chat=False):
    api.check(api.read_cue(source) == reviewed, "Cue changed. Open it again.")
    doc, digest = reviewed
    folder = source.parent / ("take-" + doc["id"])
    if not os.path.lexists(folder):
        return None
    try:
        ordinary(folder)
        attempt, attempt_digest = read_record(folder / "attempt.json")
        receipt, _ = read_record(folder / "receipt.json")
        _, payload, estimate = api.request_for(doc)
        api.check(attempt.get("model") == payload["model_id"] and
                  type(attempt.get("estimatedCredits")) is int and attempt["estimatedCredits"] == estimate)
        legacy = ("attemptSha256" not in receipt and "attemptId" not in attempt and "estimateCap" not in attempt)
        if legacy:
            # Preserve local playback of older folders. Separate file hashes
            # cannot associate an older debit with this particular request.
            api.check(not for_chat)
        else:
            api.check(receipt.get("attemptSha256") == attempt_digest and
                      type(attempt.get("estimateCap")) is int and estimate <= attempt["estimateCap"] <= 4000)
        audio = folder / "take.mp3"
        api.check(32 <= ordinary(audio) <= 32 * 1024 * 1024 and audio.is_file())
        with audio.open("rb") as stream:
            raw = stream.read(32 * 1024 * 1024 + 1)
        api.check(32 <= len(raw) <= 32 * 1024 * 1024)
        api.check(attempt.get("sourceSha256") == digest
                  and receipt.get("audioSha256") == hashlib.sha256(raw).hexdigest()
                  and (raw.startswith(b"ID3") or raw[:1] == b"\xff" and raw[1] & 224 == 224))
        cost = None if legacy else receipt.get("reportedCredits")
        api.check(cost is None or (type(cost) is int and 0 <= cost < 10**10))
        if for_chat:
            # Hand back the exact bytes verified above, without a second read.
            return raw, cost
        return audio, cost
    except (api.Refused, ValueError, OSError):
        raise api.Refused("Prior attempt incomplete or changed. Check local files and provider history. "
                          "No automatic retry.") from None


def prepare_another(source, reviewed):
    api.check(verified_take(source, reviewed), "Check the completed take before preparing another.")
    doc = dict(reviewed[0], id=secrets.token_hex(16))
    path = source.with_name("voice-cue-" + doc["id"] + ".json")
    api.write(path, doc)
    return path


def playback_command(path):
    """Only fixed local players may open a reviewed MP3. Never use a browser."""
    if sys.platform == "darwin":
        return ["/usr/bin/afplay", str(path)]
    if Path("/usr/bin/mpg123").is_file():
        return ["/usr/bin/mpg123", "-q", str(path)]
    if Path("/usr/bin/ffplay").is_file():
        return ["/usr/bin/ffplay", "-nodisp", "-autoexit", "-protocol_whitelist", "file",
                "-f", "mp3", str(path)]
    raise api.Refused("Install mpg123 or ffplay for local playback, or use Attach take in Voice Studio.")


class Player:
    """Keep control of playback so Stop, closing the view and switching cues work."""
    def __init__(self):
        self.alias = "take" + secrets.token_hex(6)
        self.open = False
        self.child = None

    def command(self, text):
        return ctypes.windll.winmm.mciSendStringW(text, None, 0, None)

    def play(self, path):
        self.stop()
        api.check(path.is_absolute() and path.name == "take.mp3" and '"' not in str(path)
                  and str(path).isprintable(), "Choose a verified local audio take.")
        if os.name != "nt":
            command = playback_command(path)
            try:
                self.child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                              stderr=subprocess.DEVNULL, close_fds=True)
            except OSError:
                raise api.Refused("Playback unavailable. Use Attach take in Voice Studio.") from None
            return
        api.check(self.command(f'open "{path}" type mpegvideo alias {self.alias}') == 0,
                  "Windows could not open this take. Use Attach take in Voice Studio.")
        self.open = True
        if self.command("play " + self.alias):
            self.stop()
            raise api.Refused("Playback failed. Check your audio device.")

    def stop(self):
        if self.child is not None:
            child, self.child = self.child, None
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=.5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=.5)
        if self.open:
            self.command("close " + self.alias)
            self.open = False


def run_operation(events, action, key, source, reviewed, cap):
    """Worker communicates only through queues. Tk widgets stay on the UI thread."""
    details = []

    def ask(message):
        answer = Queue(maxsize=1)
        events.put(("ask", ("\n".join(details), message, answer)))
        try:
            return answer.get(timeout=90)
        except Empty:
            raise api.Refused("Confirmation expired. No generation request sent.") from None

    try:
        call = api.client(key)
        if action == "balance":
            result = api.balance(call(api.SUBSCRIPTION))
        elif action == "voices":
            result = api.catalog(call, ask, lambda _: None)
        elif action == "generate":
            api.generate(call, source, reviewed, cap, ask, details.append)
            result = verified_take(source, reviewed)
        else:
            raise api.Refused("Unknown action.")
        events.put((action, result))
    except api.Refused as error:
        events.put(("error", str(error)))
    except Exception:
        events.put(("error", "Stopped. Check the cue, connection and account history. No automatic retry."))


class Window:
    def __init__(self, root, linked=False):
        self.linked = linked
        self.root = root
        self.source = self.reviewed = self.events = None
        self.voices = self.counts = None
        self.player = Player()
        self.status = tk.StringVar(root, "Offline. Choose an exported cue or use an optional account lookup.")
        self.summary = tk.StringVar(root, "No cue selected")
        self.estimate = tk.StringVar(root, "Estimate unavailable")
        self.balance = tk.StringVar(root, "No subscription snapshot")
        self.take = tk.StringVar(root, "No take loaded")
        self.buttons = {}
        root.title("Voice Studio  ·  ElevenLabs")
        root.geometry("800x700")
        root.minsize(680, 650)
        root.protocol("WM_DELETE_WINDOW", self.close)
        root.bind("<Unmap>", lambda e: self.player.stop() if e.widget == root else None)
        style = ttk.Style(root)
        style.theme_use("clam")
        style.configure(".", background="#202329", foreground="#edf1f6", font=(FONT, 10),
                        fieldbackground="#18191c", insertcolor="#edf1f6", bordercolor="#414651")
        style.configure("TButton", padding=(10, 6), background="#303643", focuscolor="#aac9fa")
        style.map("TButton", background=[("active", "#394861")], foreground=[("disabled", "#919aa6")])
        style.configure("TNotebook.Tab", padding=(14, 7), background="#282d36")
        style.map("TNotebook.Tab", background=[("selected", "#354563")])
        style.configure("Accent.TLabel", foreground="#aac9fa", font=(FONT, 11, "bold"))
        root.configure(bg="#202329")
        shell = ttk.Frame(root, padding=16)
        shell.pack(fill="both", expand=True)
        ttk.Label(shell, text="Voice Studio", font=(FONT, 17, "bold")).pack(anchor="w")
        ttk.Label(shell, text="Local review  ·  Each provider action requires a fresh key.").pack(anchor="w", pady=(0, 12))
        tabs = ttk.Notebook(shell)
        tabs.pack(fill="both", expand=True)
        cue = ttk.Frame(tabs, padding=14)
        account = ttk.Frame(tabs, padding=14)
        tabs.add(cue, text="Review & generate")
        tabs.add(account, text="Voices & balance")
        tabs.bind("<<NotebookTabChanged>>", lambda _: self.player.stop())
        top = self.row(cue)
        self.button(top, "open", "Open cue…", self.choose)
        ttk.Label(top, textvariable=self.summary).pack(side="left", padx=6)
        self.label(cue, text=("Close after generation to review the saved take in chat. No chat messages are shared."
                              if linked else "In Voice Studio, select a current cue and choose Prepare an ElevenLabs take → Export current cue."))
        preview = ttk.Frame(cue)
        preview.pack(fill="both", expand=True, pady=8)
        self.script = tk.Text(preview, height=4, width=40, wrap="word", font=(FONT, 11),
                              bg="#16191e", fg="#ebecf1", padx=10, pady=8, state="disabled")
        bar = ttk.Scrollbar(preview, command=self.script.yview)
        self.script.configure(yscrollcommand=bar.set)
        bar.pack(side="right", fill="y")
        self.script.pack(fill="both", expand=True)
        self.label(cue, textvariable=self.estimate, style="Accent.TLabel")
        self.label(cue, text="Estimate only. The cap checks estimated credits and cannot limit the final debit. "
                            "Check your key quota and provider rates. ElevenLabs may retain submitted text and audio.")
        generation = self.row(cue)
        ttk.Label(generation, text="Estimate cap in credits").pack(side="left")
        self.cap = ttk.Entry(generation, width=8)
        self.cap.pack(side="left", padx=10)
        self.button(generation, "generate", "Check cost & review online…", lambda: self.start("generate"))
        ttk.Separator(cue).pack(fill="x", pady=8)
        self.label(cue, textvariable=self.take)
        playback = self.row(cue)
        self.button(playback, "play", "Play take", self.play)
        self.button(playback, "stop", "Stop", self.player.stop)
        self.button(playback, "another", "Prepare another take…", self.another)
        self.label(cue, text="Use Attach take in Voice Studio to accept, adjust or reject the saved MP3.")
        self.label(account, textvariable=self.balance, style="Accent.TLabel")
        actions = self.row(account)
        self.button(actions, "balance", "Check balance online…", lambda: self.start("balance"))
        self.button(actions, "counts", "Save counts…", lambda: self.save("counts"))
        self.label(account, text="Standard premade voices  ·  No sample audio is downloaded.")
        voices = self.row(account)
        self.button(voices, "voices", "Browse online…", lambda: self.start("voices"))
        self.button(voices, "save", "Save voice list…", lambda: self.save("voices"))
        catalog = ttk.Frame(account)
        catalog.pack(fill="both", expand=True, pady=8)
        self.list = tk.Listbox(catalog, bg="#16191e", fg="#edf1f6", font=(FONT, 10), height=8)
        bar = ttk.Scrollbar(catalog, command=self.list.yview)
        self.list.configure(yscrollcommand=bar.set)
        bar.pack(side="right", fill="y")
        self.list.pack(fill="both", expand=True)
        self.label(account, text="Use Import voice list or Read subscription snapshot in the offline workspace.")
        ttk.Label(shell, textvariable=self.status, wraplength=610, justify="left").pack(anchor="w", pady=(10, 0))
        self.refresh()

    def row(self, parent):
        row = ttk.Frame(parent)
        row.pack(fill="x", pady=5)
        return row

    def label(self, parent, **kw):
        ttk.Label(parent, wraplength=590, justify="left", **kw).pack(anchor="w", pady=3)

    def button(self, parent, name, text, command):
        widget = ttk.Button(parent, text=text, command=lambda: self.guard(command))
        widget.pack(side="left", padx=(0, 6))
        self.buttons[name] = widget

    def guard(self, command):
        if self.events is not None:
            return
        try:
            command()
        except api.Refused as error:
            self.status.set(str(error))
        except Exception:
            self.status.set("Check file access, local playback and the selected cue.")

    def refresh(self):
        for name, button in self.buttons.items():
            ready = self.events is None and name not in ("generate", "play", "another")
            if self.linked and name == "open":
                ready = False
            if name == "counts":
                ready = ready and self.counts is not None
            if name == "save":
                ready = ready and self.voices is not None
            button.configure(state="normal" if ready else "disabled")
        self.cap.configure(state="normal" if self.events is None else "disabled")
        if self.events is not None or not self.source:
            return
        self.take.set("No verified take")
        item = verified_take(self.source, self.reviewed)
        if item:
            path, cost = item
            warning = cost is None or cost > api.request_for(self.reviewed[0])[2]
            self.take.set(f"{path.parent.name}/take.mp3\nReported credits {cost if cost is not None else 'unknown'}"
                          + (" · Check provider history and rates" if warning else ""))
            self.buttons["play"].configure(state="normal")
            if not self.linked:
                self.buttons["another"].configure(state="normal")
        else:
            self.take.set("New take folder beside the cue  ·  " + self.source.name[:44])
            self.buttons["generate"].configure(state="normal")

    def choose(self):
        path = filedialog.askopenfilename(parent=self.root, title="Open exported cue", filetypes=[("Voice cue", "*.json")])
        if path:
            self.load(Path(path))

    def load(self, source):
        reviewed = api.read_cue(source)
        self.player.stop()
        self.source, self.reviewed = source, reviewed
        doc = reviewed[0]
        _, payload, estimate = api.request_for(doc)
        self.summary.set(("Voice  " + doc["voice"]) if doc["voice"] else f"Sound effect  ·  {doc['seconds']} seconds")
        self.estimate.set(f"{estimate} estimated credits  ·  {payload['model_id']}  ·  MP3")
        self.script.configure(state="normal")
        self.script.delete("1.0", "end")
        self.script.insert("1.0", doc["text"])
        self.script.yview_moveto(0)
        self.script.configure(state="disabled")
        self.cap.delete(0, "end")
        self.status.set("Review the text above. No connection was made.")
        self.refresh()

    def another(self):
        if messagebox.askokcancel("Prepare another take", "Save a new local cue beside this one? "
                                  "The current take stays intact. Generation needs a new cost review.",
                                  parent=self.root, default="cancel"):
            self.load(prepare_another(self.source, self.reviewed))

    def play(self):
        item = verified_take(self.source, self.reviewed)
        api.check(item, "No verified take.")
        self.player.play(item[0])

    def save(self, action):
        data = self.voices if action == "voices" else self.counts
        path = filedialog.asksaveasfilename(parent=self.root, title="Choose a new local file",
                                            initialfile=action + ".json", defaultextension=".json")
        if path:
            api.check(Path(path).suffix.lower() == ".json", "Choose a new JSON file.")
            api.write(Path(path), data)
            self.status.set("Saved locally. Import this file in Voice Studio.")

    def start(self, action):
        if self.events is not None:
            return
        cap = None
        if action == "generate":
            api.check(self.source and not verified_take(self.source, self.reviewed), "Open a fresh cue.")
            value = self.cap.get()
            api.check(value.isascii() and value.isdecimal() and len(value) <= 4
                      and api.request_for(self.reviewed[0])[2] <= int(value) <= 4000,
                      "Enter a whole estimate cap covering the cue, at most 4000 credits.")
            cap = int(value)
        self.player.stop()
        key = simpledialog.askstring("Connect to ElevenLabs", "Contact api.elevenlabs.io for this operation?\n"
                                     "Enter a restricted API key. It will not be saved.\n"
                                     "Generation needs a second confirmation.", show="*", parent=self.root)
        if not key:
            return
        self.events = Queue()
        self.refresh()
        self.status.set("Checking ElevenLabs. No automatic retries.")
        try:
            Thread(target=run_operation, args=(self.events, action, key, self.source, self.reviewed, cap),
                   daemon=True).start()
        except RuntimeError:
            self.events = None
            self.refresh()
            raise api.Refused("Could not start the operation. No request sent.") from None
        self.root.after(100, self.poll)

    def poll(self):
        try:
            action, result = self.events.get_nowait()
        except Empty:
            self.root.after(100, self.poll)
            return
        if action == "ask":
            detail, message, channel = result
            answer = simpledialog.askstring("Confirm this operation", detail + "\n\n" + message,
                                            parent=self.root)
            channel.put(answer or "")
            self.status.set("Waiting for the result. Do not submit again.")
            self.root.after(100, self.poll)
            return
        self.events = None
        if action == "balance":
            used, limit, left = result
            self.balance.set(f"Snapshot  ·  {left} remaining  ·  {used} of {limit} used")
            self.counts = dict(character_count=used, character_limit=limit)
            self.status.set("Counts remain in memory until saved. Generation checks again.")
        elif action == "voices":
            self.voices = result
            self.list.delete(0, "end")
            for item in result["voices"]:
                self.list.insert("end", item["name"] + "   ·   " + item["voice_id"])
            self.status.set("Premade voices loaded. Save and import to assign a character.")
        elif action == "generate":
            self.status.set("Take saved. Review the MP3 before attaching it to the cue.")
        else:
            self.status.set(result)
        self.guard(self.refresh)

    def close(self):
        if self.events is not None:
            self.status.set("An operation is active. Wait for its result before closing.")
            return
        self.player.stop()
        self.root.destroy()


def reply_for(source, reviewed):
    import base64
    item = verified_take(source, reviewed, for_chat=True)
    if not item:
        return {"status": "draft"}
    data, reported = item
    digest = hashlib.sha256(data).hexdigest()
    return {"status": "saved", "audio": base64.b64encode(data).decode("ascii"),
            "sha256": digest, "reported": reported}


def from_chat(root, source, out):
    """Accept one bounded cue over an inherited pipe. Only a reviewed take can come back."""
    import json
    cue = api.decode(source.read(65537))
    api.request_for(cue)
    folder = filedialog.askdirectory(parent=root, mustexist=True, title="Choose a private local folder for this cue and take")
    if not folder:
        root.destroy()
        result = {"status": "cancelled"}
    else:
        directory = Path(folder)
        api.check(directory.is_absolute() and not directory.drive.startswith("\\\\")
                  and ".." not in directory.parts and directory.is_dir())
        if os.name == "nt":
            api.check(ctypes.windll.kernel32.GetDriveTypeW(directory.anchor) == 3)
        for part in [*reversed(directory.parents), directory]:
            ordinary(part)
        path = directory / ("voice-cue-" + cue["id"] + ".json")
        api.check(not os.path.lexists(directory / ("take-" + cue["id"])))
        api.write(path, cue)
        window = Window(root, linked=True)
        window.load(path)
        api.check(window.reviewed[0] == cue)
        root.deiconify()
        root.mainloop()
        result = reply_for(path, window.reviewed)
    out.write(json.dumps(dict(result, id=cue["id"]), separators=(",", ":")).encode("ascii"))
    out.flush()


def main():
    root = tk.Tk()
    Window(root)
    root.mainloop()


if __name__ == "__main__":
    main()
