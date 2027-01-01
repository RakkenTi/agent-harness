"""Local Meshy proposal and approval window. No network access on launch."""
from contextlib import closing
import ctypes
from importlib.util import module_from_spec, spec_from_file_location
import os
from pathlib import Path
from queue import Empty, Queue
import re
import sqlite3
import sys
from threading import Thread
import tkinter as tk
from tkinter import filedialog, simpledialog, ttk
from tkinter.scrolledtext import ScrolledText

FONT = "Segoe UI" if os.name == "nt" else "Helvetica" if sys.platform == "darwin" else "Sans"


# Load only the reviewed sibling. The process may start from any working directory.
_spec = spec_from_file_location("prototype_adapter", Path(__file__).resolve().with_name("adapter.py"))
api = module_from_spec(_spec)
_spec.loader.exec_module(api)


def local(path):
    """Reject Windows shares and redirected components before opening a selection."""
    api.require(path.is_absolute() and ".." not in path.parts, "Choose a local absolute path.")
    if os.name == "nt":
        api.require(re.fullmatch(r"[A-Za-z]:", path.drive)
                    and ctypes.windll.kernel32.GetDriveTypeW(path.anchor) in (2, 3)
                    and ":" not in str(path)[2:], "Choose a local drive.")
    for part in [*reversed(path.parents), path]:
        try:
            info = part.lstat()
        except FileNotFoundError:
            continue
        api.require(not (getattr(info, "st_file_attributes", 0) & 0x400) and not part.is_symlink(),
                    "Choose a local folder without links or redirection.")
    return path


def reservations(store, job):
    if not local(store).exists():
        return 0, None
    with closing(sqlite3.connect(store.as_uri() + "?mode=ro", uri=True, timeout=.3)) as db:
        held = db.execute("SELECT coalesce(sum(held),0) FROM jobs").fetchone()[0]
        row = db.execute("SELECT id,spec,task FROM jobs WHERE id=? OR spec=?", (job[0], job[3])).fetchone()
    if row:
        api.require(row[:2] == (job[0], job[3]), "Duplicate or changed request. Open the original proposal.")
        if row[2]:
            api.identifier(row[2])
    return held, row


def perform(action, key, folder, store, job, caps, limits, approval, recover):
    """Worker thread. No Tk objects, background polling, redirects or retries."""
    api.verify_key(key)
    if action != "submit":
        api.require(local(folder).is_dir(), "Select an existing private output folder.")
    if action == "balance":
        amount = api.balance(key)
        saved = api.save("mesh-prices", dict(balance=amount, prices=dict(geometry=api.PRICES),
                         source="API v2 balance and local public mesh-only price table"), folder)
        return f"Balance at check · {amount} credits. Import prices from {saved.name}."
    api.require(action in ("submit", "status", "download") and job is not None)
    local(store).parent.mkdir(mode=0o700, exist_ok=True)
    with closing(api.ledger(store)) as db:
        if action == "submit":
            phrase, source, reviewed, started = approval
            tid = api.submit(db, job, caps, key, *limits, lambda _: phrase,
                             source=source, reviewed=reviewed, started=started)
            return f"Submitted once. Task {tid}. Check status when ready."
        api.require(not recover or action == "status")
        task, receipt = api.review(db, job, key, recover)
    saved = api.save("mesh-task", receipt, folder)
    paid = task.get("consumed_credits")
    result = (f"{receipt['status']} · {receipt['progress']}% · provider credits "
              f"{paid if paid is not None else 'unknown'}. Receipt {saved.name}.")
    if action == "download" and receipt["status"] == "SUCCEEDED":
        try:
            model = api.save("mesh-model", api.asset_bytes(task), folder)
        except Exception:
            return result + " GLB unavailable. Check the size limit, task expiry and local folder."
        result += f" Model {model.name}."
    return result


def safe_call(work):
    try:
        return work()
    except api.Stop as error:
        return str(error)
    except Exception:
        # Provider responses, signed URLs, keys and exception traces stay out of the UI.
        return "Stopped. Check the selected files, connection and local reservation before retrying."


class Window(tk.Tk):
    def readprofile(self, *args):
        # Never load startup scripts from the current directory or home.
        pass

    def __init__(self, store=None):
        super().__init__(className="MeshyReview")
        self.title("Meshy prototypes")
        self.store = store or Path.home() / ".agent-harness-meshy" / "reservations.sqlite"
        self.jobs, self.caps, self.busy = [], {}, False
        self.results = Queue()
        self.protocol("WM_DELETE_WINDOW", self.close)
        self.columnconfigure(0, weight=1)
        self.rowconfigure(0, weight=1)
        pane = ttk.Frame(self, padding=18)
        pane.grid(sticky="nsew")
        pane.columnconfigure(0, weight=1)
        pane.rowconfigure(4, weight=1)
        ttk.Label(pane, text="Meshy prototypes", font=(FONT, 16, "bold")).grid(sticky="w")
        ttk.Label(pane, text="Review offline. Online actions ask for a key each time. No saved keys.").grid(sticky="w")
        top = ttk.Frame(pane)
        top.grid(sticky="ew", pady=10)
        top.columnconfigure(1, weight=1)
        self.open = ttk.Button(top, text="Open proposal…", command=self.choose)
        self.open.grid(row=0, column=0)
        self.items = ttk.Combobox(top, state="disabled")
        self.items.grid(row=0, column=1, sticky="ew", padx=(8, 0))
        self.items.bind("<<ComboboxSelected>>", self.select)
        self.summary = tk.StringVar(value="Choose a meshy-proposal.json exported from the local workbench.")
        ttk.Label(pane, textvariable=self.summary, wraplength=650).grid(sticky="w")
        self.preview = ScrolledText(pane, width=76, height=8, wrap="word", relief="flat",
                                    padx=10, pady=8, font=(FONT, 10), state="disabled")
        self.preview.grid(sticky="nsew", pady=8)
        self.reserve = tk.StringVar()
        ttk.Label(pane, textvariable=self.reserve, wraplength=650).grid(sticky="w")
        controls = ttk.LabelFrame(pane, text="Independent Meshy spending limits · credits", padding=10)
        controls.grid(sticky="ew", pady=10)
        self.job_cap = tk.StringVar(value="0")
        self.total_cap = tk.StringVar(value="0")
        self.fields = []
        for name, value in [("This job", self.job_cap), ("Cumulative on this profile", self.total_cap)]:
            ttk.Label(controls, text=name).pack(side="left")
            entry = ttk.Entry(controls, textvariable=value, width=9)
            entry.pack(side="left", padx=10)
            self.fields.append(entry)
        self.send = ttk.Button(controls, text="Review paid submission…", command=lambda: self.start("submit"))
        self.send.pack(side="right")
        ttk.Label(pane, text="Online · choose a private folder for new files. Existing files stay intact.").grid(sticky="w")
        row = ttk.Frame(pane)
        row.grid(sticky="ew", pady=6)
        self.buttons = {}
        for action, name in [("balance", "Save balance & prices…"), ("status", "Check status…"),
                             ("download", "Retrieve GLB…")]:
            button = ttk.Button(row, text=name, command=lambda op=action: self.start(op))
            button.pack(side="left", padx=(0, 8))
            self.buttons[action] = button
        self.message = tk.StringVar(value="Ready for local review.")
        ttk.Label(pane, textvariable=self.message, wraplength=650, justify="left").grid(sticky="w")
        self.minsize(680, 530)
        self.refresh()

    def close(self):
        if self.busy:
            self.message.set("Wait for this request to finish. Closing cannot cancel a remote task.")
        else:
            self.destroy()

    def choose(self):
        if self.busy:
            return
        name = filedialog.askopenfilename(parent=self, title="Open a reviewed proposal",
                                          filetypes=[("Meshy proposal", "*.json")])
        if not name:
            return
        self.jobs, self.caps = [], {}
        self.items.set("")
        self.message.set(safe_call(lambda: self.load(Path(name))))
        self.refresh()

    def load(self, path):
        self.jobs, self.caps = api.proposal(local(path))
        self.source = path
        self.items.configure(values=[f"{i}   {body['ai_model']}   ·   {cost} credits   ·   {rid[:8]}"
                                     for i, (rid, body, cost, _) in enumerate(self.jobs, 1)])
        self.items.current(0)
        return "Loaded offline. Reopen the file to review changes."

    def select(self, event):
        if not self.busy:
            self.refresh()
            self.message.set("Selection changed. Limits reset for this item.")

    def refresh(self):
        self.job = None
        self.pending = None
        self.open.configure(state="disabled" if self.busy else "normal")
        self.items.configure(state="readonly" if self.jobs and not self.busy else "disabled")
        self.send.configure(state="disabled")
        for field in self.fields:
            field.configure(state="disabled")
        for name, button in self.buttons.items():
            button.configure(state="normal" if not self.busy and name == "balance" else "disabled")
        if self.busy:
            return
        self.job_cap.set("0")
        self.total_cap.set("0")
        index = self.items.current()
        self.reserve.set("")
        self.preview.configure(state="normal")
        self.preview.delete("1.0", tk.END)
        if index < 0 or index >= len(self.jobs):
            self.summary.set("Choose a reviewed proposal.")
            self.preview.configure(state="disabled")
            return
        job = self.jobs[index]
        rid, body, cost, _ = job
        self.summary.set(f"{cost} credits estimated · {body['ai_model']} · {body['target_polycount']:,} "
                         f"{body['topology']} faces · untextured GLB\nRequest {rid}")
        self.preview.insert("1.0", body["prompt"])
        self.preview.configure(state="disabled")
        try:
            held, record = reservations(self.store, job)
        except Exception as exc:
            self.reserve.set(str(exc) if isinstance(exc, api.Stop) else "Cannot verify the local ledger. Actions paused.")
            return
        self.job = job
        self.pending = record
        state = "No local submission." if not record else ("Task " + record[2] if record[2] else
                "Uncertain submission. Use Check status with the existing task ID.")
        self.reserve.set(f"Planned limits · job {self.caps['job']} · batch {self.caps['batch']} · "
                         f"reserve {self.caps['reserve']} · held on profile {held}\n{state}")
        if record:
            self.buttons["status"].configure(state="normal")
            self.buttons["download"].configure(state="normal" if record[2] else "disabled")
        else:
            self.send.configure(state="normal")
            for field in self.fields:
                field.configure(state="normal")

    def start(self, action):
        if self.busy:
            return
        self.message.set(safe_call(lambda: self.prepare(action)))

    def prepare(self, action):
        job, caps, record = self.job, self.caps, self.pending
        folder = approval = recover = None
        limits = (0, 0)
        if action == "submit":
            api.require(job and not record)
            fields = (self.job_cap.get().strip(), self.total_cap.get().strip())
            api.require(all(re.fullmatch(r"[0-9]{1,7}", text) for text in fields),
                        "Enter both limits as whole credits.")
            limits = tuple(map(int, fields))
            api.require(all(api.whole(n, job[2]) for n in limits), "Set both credit limits to cover this job.")
            expected = api.approval(job)
            started = api.review_clock()
            reviewed = (self.jobs, caps)
            source = self.source
            phrase = simpledialog.askstring("Approve one paid mesh",
                f"Send the selected prompt to api.meshy.ai for {job[2]} estimated credits?\n"
                f"Job limit {limits[0]} · profile limit {limits[1]} · reserve {caps['reserve']}\n\n"
                "Confirm the current price and a dedicated unused key capped for this job.\n"
                "The balance cannot verify the key cap. There is no per-call price guarantee.\n\n"
                f"Approval expires in {api.APPROVAL_SECONDS} seconds, including the key and balance check.\n"
                f"Type the following to approve one submission\n{expected}", parent=self)
            api.require(phrase == expected, "No submission approved.")
            api.recheck(started, source, reviewed)
            approval = phrase, source, reviewed, started
        else:
            api.require(action == "balance" or (action in ("status", "download") and job and record))
            if action != "balance" and not record[2]:
                api.require(action == "status")
                recover = simpledialog.askstring("Recover existing task",
                    "Enter the task ID from Meshy. Only matching inputs can restore the link.", parent=self)
                api.require(recover, "Recovery cancelled.")
                api.identifier(recover)
            name = filedialog.askdirectory(parent=self, mustexist=True, title="Private local output folder")
            api.require(name, "Cancelled. No request sent.")
            folder = local(Path(name))
        key = simpledialog.askstring("Connect once to Meshy",
              f"Action · {action} via api.meshy.ai\n"
              + ("Successful models download from assets.meshy.ai without credentials.\n" if action == "download" else "")
              + "Enter the dedicated API key to proceed. Cancel to stay offline.", show="*", parent=self)
        api.require(key, "Cancelled. No request sent.")
        api.verify_key(key)
        store, results = self.store, self.results
        def work():
            results.put(safe_call(lambda: perform(action, key, folder, store, job, caps, limits, approval, recover)))
        thread = Thread(target=work)
        thread.start()
        self.busy = True
        self.refresh()
        self.after(80, self.complete)
        return "Waiting for Meshy. No automatic retries."

    def complete(self):
        try:
            message = self.results.get_nowait()
        except Empty:
            self.after(80, self.complete)
            return
        self.busy = False
        self.refresh()
        if self.pending and not self.pending[2] and message.startswith("Submission uncertain"):
            message = "Reservation retained. Find the original task ID in Meshy and choose Check status."
        self.message.set(message)


def main():
    Window().mainloop()


if __name__ == "__main__":
    main()
