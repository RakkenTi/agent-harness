"""Local project handoff for the desktop launcher or isolated Python."""
import importlib.util
import sys
from pathlib import Path


def load_core():
    spec = importlib.util.spec_from_file_location("handoff", Path(__file__).with_name("handoff.py"))
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


core = load_core()


def describe(data):
    ref = data["reference"]
    lines = ["Project  " + ref["project"]]
    if ref["work"]:
        lines.append(f"Hub work  {ref['work']}   ·   Fence {ref['fence']}")
    if ref["resources"]:
        lines.append("Reservation aliases  " + ", ".join(ref["resources"]))
    if data["reverses"]:
        lines.append("Restores a file from  " + data["reverses"])
    lines.append("References only. Check ownership separately. No Hub connection.")
    return "\n".join(lines) + "\n\n"


def main():
    import tkinter as tk
    from tkinter import filedialog as files, messagebox as box, ttk
    from tkinter.scrolledtext import ScrolledText

    window = tk.Tk()
    window.title("Offline handoff")
    window.geometry("940x790")
    window.minsize(660, 610)
    frame = ttk.Frame(window, padding=16)
    frame.pack(fill="both", expand=True)
    ttk.Label(frame, text="Offline project handoff", font="TkHeadingFont").pack(anchor="w")
    ttk.Label(frame, text="Existing UTF-8 files only. Keep plaintext packages on trusted storage. "
              "Close editors and stop workers before applying changes.", wraplength=630).pack(anchor="w", pady=(3, 10))
    tabs = ttk.Notebook(frame)
    tabs.pack(fill="x")
    sender, receiver = [ttk.Frame(tabs, padding=10) for _ in range(2)]
    tabs.add(sender, text="Create a package")
    tabs.add(receiver, text="Review or restore")
    preview = ScrolledText(frame, wrap="char", font="TkFixedFont", height=12, undo=False)
    preview.pack(expand=True, fill="both", pady=8)
    preview.configure(state="disabled")
    preview.tag_configure("add", background="#d9f5e5", foreground="#154632")
    preview.tag_configure("remove", background="#ffe4de", foreground="#672116")
    summary = tk.StringVar(value="Select only files you have reviewed and are authorized to share.")
    last = tk.StringVar()
    ttk.Label(frame, textvariable=summary, wraplength=620).pack(anchor="w")
    ttk.Label(frame, text="Last saved package SHA-256 · keep this separately for verification").pack(anchor="w")
    ttk.Entry(frame, textvariable=last, state="readonly", font="TkFixedFont").pack(fill="x")

    def display(value):
        preview.configure(state="normal")
        preview.delete("1.0", "end")
        preview.insert("end", value)
        for i, line in enumerate(value.splitlines(), 1):
            if line.startswith(("+", "-")):
                preview.tag_add("add" if line[0] == "+" else "remove", f"{i}.0", f"{i}.end")
        preview.configure(state="disabled")
        preview.yview_moveto(0)

    def guarded(fn):
        def invoke():
            try:
                fn()
            except (ValueError, OSError, RecursionError, StopIteration) as error:
                reset()
                box.showerror("Handoff blocked", str(error) or "Selection changed. Inspect the project.")
        return invoke

    def row(parent, label, picker=None):
        group = ttk.Frame(parent)
        group.pack(fill="x", pady=2)
        ttk.Label(group, text=label, width=23).pack(side="left")
        value = tk.StringVar()
        ttk.Entry(group, textvariable=value, state="readonly" if picker else "normal").pack(
            side="left", expand=True, fill="x")
        if picker:
            def browse():
                choice = picker()
                if choice:
                    value.set(choice)
            ttk.Button(group, text="Browse…", command=browse).pack(side="left")
        value.trace_add("write", lambda *_: reset())
        return value

    def actions(parent, label, first, second_label, second):
        group = ttk.Frame(parent)
        group.pack(fill="x", pady=(9, 0))
        ttk.Button(group, text=label, command=guarded(first)).pack(side="left")
        button = ttk.Button(group, text=second_label, command=guarded(second), state="disabled")
        button.pack(side="right")
        return button

    def save_as():
        return files.asksaveasfilename(title="Choose a new file outside the project", defaultextension=".handoff",
                                       filetypes=[("Handoff", "*.handoff")])

    def reset(*_):
        nonlocal prepared, reviewed
        prepared = reviewed = None
        export.configure(state="disabled")
        apply.configure(state="disabled")
        display("")
        summary.set("Choose local files and review the changes.")

    def select():
        nonlocal prepared
        reset()
        a, b = core.project_root(base.get()), core.project_root(edits.get())
        selected = files.askopenfilenames(title="Select approved files in the edited project", initialdir=b)
        if not selected:
            return
        ref = core.reference(alias.get().strip(), work.get().strip(), int(fence.get().strip() or 0),
                             [s.strip() for s in resources.get().split(",") if s.strip()])
        prepared = core.prepare(a, b, selected, ref)
        details = [describe(prepared)]
        for item in prepared["files"]:
            original = core.read(a / item["path"])[0]
            core.require(core.digest(original) == item["base"], "Original changed. Select the files again.")
            details.append(core.diff(item["path"], original, item["text"].encode()))
        display("\n".join(details))
        summary.set(f"{len(selected)} selected. The package contains the complete revised files, including unchanged lines.")
        export.configure(state="normal")

    def create():
        output = save_as()
        if not output:
            return
        roots = [base.get(), edits.get()]
        for item in prepared["files"]:
            for root, key in zip(roots, ["base", "result"]):
                raw = core.read(Path(root) / item["path"])[0]
                core.require(core.digest(raw) == item[key], "Selected content changed. Review again.")
        if not box.askyesno("Export complete files?", "I reviewed all selected files and authorize sharing their "
                            "full revised contents. No secrets or personal information are included.", default="no"):
            return
        last.set(core.export(prepared, output, roots))
        reset()
        summary.set("Saved locally. Give the recipient the digest through a separate trusted channel.")

    def inspect():
        nonlocal reviewed
        reset()
        key = expected.get().strip().lower()
        project = destination_alias.get().strip()
        data = core.load(package.get(), key, project)
        destination = core.project_root(folder.get())
        display(describe(data) + "\n".join(item["path"] for item in data["files"]))
        summary.set("Select the existing local file matching one of the listed paths.")
        window.update_idletasks()
        selected = files.askopenfilename(title="Select one matching local file", initialdir=destination)
        if not selected:
            return
        reviewed = core.review(package.get(), key, project, destination, selected)
        display(describe(data) + "Local destination  " + str(reviewed.path) + "\n\n" + reviewed.difference)
        summary.set("Only this reviewed file can change. Choose a separate reverse package before applying.")
        apply.configure(state="normal")

    def change():
        backup = save_as()
        if not backup:
            return
        if not box.askyesno("Apply one change?", f"{reviewed.path}\n\nI reviewed this diff, checked the applicable "
                            "reservation, and have exclusive access. All other writers are stopped.", default="no"):
            return
        last.set(core.apply(reviewed, backup, exclusive=True))
        reset()
        summary.set("Updated one file. Keep the reverse package and its digest to restore through this tab.")

    prepared = reviewed = None
    alias = row(sender, "Project alias")
    base = row(sender, "Original project", files.askdirectory)
    edits = row(sender, "Edited project", files.askdirectory)
    work = row(sender, "Hub work ID (optional)")
    fence = row(sender, "Hub fence (optional)")
    resources = row(sender, "Aliases, comma separated")
    export = actions(sender, "Select changed files…", select, "Save reviewed package…", create)
    package = row(receiver, "Package or backup", lambda: files.askopenfilename(filetypes=[("Handoff", "*.handoff")]))
    expected = row(receiver, "Trusted SHA-256")
    destination_alias = row(receiver, "Expected project alias")
    folder = row(receiver, "Local project", files.askdirectory)
    apply = actions(receiver, "Verify and choose file…", inspect, "Back up and apply…", change)
    tabs.bind("<<NotebookTabChanged>>", reset)
    window.mainloop()


if __name__ == "__main__":
    main()
