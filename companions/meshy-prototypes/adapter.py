"""Optional Meshy API v2 terminal adapter. No credentials in arguments or files."""
import argparse
from contextlib import closing
import getpass
import hashlib
from http.client import HTTPSConnection
import json
import os
from pathlib import Path
import re
import sqlite3
import ssl
import struct
import sys
import time
from urllib.parse import urlsplit
import uuid
import warnings

# Public Text to 3D mesh-only price table. Recheck before changing any options.
PRICES = {"meshy-t3": 10, "meshy-t2.5": 5, "meshy-t2": 5}
FACES = {"meshy-t3": {"quad": 25000, "triangle": 50000},
         "meshy-t2.5": {"triangle": 30000}, "meshy-t2": {"triangle": 15000}}
API = "api.meshy.ai"
CDN = "assets.meshy.ai"
JSON_LIMIT = 512 * 1024
GLB_LIMIT = 12 * 1024 * 1024
APPROVAL_SECONDS = 90


class Stop(Exception):
    pass


def require(ok, message="Check proposal fields, limits and supported models."):
    if not ok:
        raise Stop(message)


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "Duplicate JSON field.")
    return dict(pairs)


def decode(data):
    require(len(data) <= JSON_LIMIT, "JSON exceeds 512 KiB.")
    return json.loads(data.decode("utf-8"), object_pairs_hook=unique)


def whole(value, low=0, high=1000000):
    return type(value) is int and low <= value <= high


def identifier(value):
    require(type(value) is str and str(uuid.UUID(value)) == value, "Invalid request or task ID.")
    return value


def exact(value, fields):
    require(type(value) is dict and set(value) == set(fields.split()))


def proposal(path):
    path = path.absolute()
    require(not path.drive.startswith("\\") and ".." not in path.parts, "Select a local proposal JSON file.")
    if os.name == "nt":
        import ctypes
        require(ctypes.windll.kernel32.GetDriveTypeW(path.anchor) in (2,3), "Choose a local drive.")
    for part in [*reversed(path.parents),path]:
        require(not part.is_symlink() and not getattr(part.lstat(), "st_file_attributes", 0) & 0x400,
                "Select a local proposal without redirected folders.")
    require(path.is_file(), "Select a local proposal JSON file.")
    with path.open("rb") as file:
        p = decode(file.read(JSON_LIMIT + 1))
    exact(p, "format tool authorization permittedSpend estimateSource estimatedCredits planningLimits items")
    require(p["format"] == "meshy-proposal/1" and p["tool"] == "text_to_3d_preview"
            and p["authorization"] is False and whole(p["permittedSpend"], 0, 0)
            and p["estimateSource"] == "Unverified local snapshot")
    caps = p["planningLimits"]
    exact(caps, "batch job reserve")
    require(all(whole(n) for n in caps.values()))
    require(type(p["items"]) is list and 1 <= len(p["items"]) <= 64)
    seen, specs, jobs = set(), set(), []
    for item in p["items"]:
        exact(item, "args credits")
        a = item["args"]
        exact(a, "request_id prompt ai_model topology target_polycount")
        rid = identifier(a["request_id"])
        require(uuid.UUID(rid).version == 4 and rid not in seen)
        seen.add(rid)
        model, prompt = a["ai_model"], a["prompt"]
        require(model in PRICES, "Choose meshy-t3, meshy-t2.5 or meshy-t2. No model substitutions.")
        require(type(prompt) is str and prompt.strip() and len(prompt.encode("utf-16-le")) <= 1600
                and all(c.isprintable() or c == "\n" for c in prompt)
                and not re.search(r"(?i)(?:https?:|file:|[a-z]:[\\/]|\\{2}|(?:msy|sk)[-_]\w{12,}|"
                                  r"bearer\s+|(?:api[-_ ]?key|authorization)\s*[:=])", prompt),
                "Use a plain prompt without paths, URLs, controls or credentials.")
        require(whole(a["target_polycount"], 100, FACES[model].get(a["topology"], 0)))
        cost = PRICES[model]
        require(whole(item["credits"]) and item["credits"] == cost <= caps["job"],
                "Check the public model price, local estimate and per-job limit.")
        body = {k: a[k] for k in ("prompt", "ai_model", "topology", "target_polycount")}
        body.update(should_texture=False, target_formats=["glb"])
        signature = dict(body, prompt=" ".join(prompt.casefold().split()))
        spec = hashlib.sha256(json.dumps(signature, sort_keys=True).encode()).hexdigest()
        require(spec not in specs, "Duplicate geometry request.")
        specs.add(spec)
        jobs.append((rid, body, cost, spec))
    total = sum(job[2] for job in jobs)
    require(whole(p["estimatedCredits"]) and total == p["estimatedCredits"] <= caps["batch"],
            "Check the proposal total and batch limit.")
    return jobs, caps


def fetch(host, path, key=None, body=None):
    asset = host == CDN
    require((asset and key is None and body is None) or (host == API and key and
            (body is None or path == "/openapi/v2/text-to-3d")))
    headers = {} if asset else {"Authorization": "Bearer " + key}
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        headers["Content-Type"] = "application/json"
    limit = GLB_LIMIT if asset else JSON_LIMIT
    # Fixed TLS origin, one attempt. No redirects, cookie jar or ambient proxy credentials.
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    tls.load_default_certs()
    with closing(HTTPSConnection(host, timeout=12, context=tls)) as conn:
        conn.request("POST" if data else "GET", path, data, headers)
        with conn.getresponse() as reply:
            require(reply.status == (202 if data else 200), f"Meshy returned HTTP {reply.status}.")
            require(reply.length is None or reply.length <= limit, "Response exceeds the size limit.")
            end, buf = time.monotonic() + 30, bytearray()
            while True:
                chunk = reply.read1(min(65536, limit + 1 - len(buf)))
                require(time.monotonic() <= end, "Transfer timed out.")
                if not chunk:
                    break
                buf.extend(chunk)
                require(len(buf) <= limit, "Response exceeds the size limit.")
            return bytes(buf) if asset else decode(buf)


def balance(key):
    data = fetch(API, "/openapi/v2/balance", key)
    require(isinstance(data, dict) and whole(data.get("balance")), "Usable balance is unknown.")
    return data["balance"]


def asset_bytes(task):
    require(task["status"] == "SUCCEEDED", "Wait for a successful task before downloading.")
    raw = task["output"]["model_urls"]["glb"]
    require(type(raw) is str and len(raw) <= 8192 and raw.isascii() and raw.isprintable())
    url = urlsplit(raw)
    require(url.scheme == "https" and url.netloc == CDN and not url.fragment
            and url.path.startswith("/") and url.path.endswith(".glb") and "\\" not in raw,
            "Unsupported asset URL.")
    data = fetch(CDN, url.path + ("?" + url.query if url.query else ""))
    require(28 <= len(data) <= GLB_LIMIT and data[:12] == struct.pack("<4sII", b"glTF", 2, len(data)),
            "Expected a bounded binary glTF 2.0 file.")
    return data


def review(db, job, key, recover=None):
    rid, body, cost, spec = job
    row = db.execute("SELECT task, spec FROM jobs WHERE id=?", (rid,)).fetchone()
    require(row and row[1] == spec, "No matching local reservation for this request.")
    require(not recover or row[0] is None, "This request already has a task ID.")
    tid = identifier(row[0] or recover)
    task = fetch(API, "/openapi/v2/tasks/" + tid, key)
    require(task.get("id") == tid and task.get("type") == "text-to-3d", "Task ID or type mismatch.")
    if recover:
        source = task.get("input")
        require(isinstance(source, dict) and all(source.get(k) == v for k, v in body.items()),
                "Task input does not match this proposal. Reservation retained.")
    progress, status, paid = task.get("progress"), task.get("status"), task.get("consumed_credits")
    require(whole(progress, 0, 100) and status in ("PENDING", "IN_PROGRESS", "SUCCEEDED", "FAILED", "CANCELED"))
    require(paid is None or whole(paid))
    # A running task may report partial consumption. Keep its full reservation
    # against the next balance check until the provider gives a terminal total.
    incomplete = status == "SUCCEEDED" and progress != 100
    pending = status in ("PENDING", "IN_PROGRESS") or paid is None or incomplete
    with db:
        row = db.execute("UPDATE jobs SET task=?, held=max(held, ?), pending=? "
                         "WHERE id=? AND (task IS NULL OR task=?)",
                         (tid, paid or cost, int(pending), rid, tid))
        require(row.rowcount == 1, "This reservation changed. Check the ledger.")
    # Even a contradictory response can signal a larger debit. Persist the
    # high-water mark before refusing to issue a successful result.
    require(not incomplete, "Incomplete success receipt. Reservation retained.")
    print("Provider consumption in credits", paid if paid is not None else "unknown")
    return task, dict(format="meshy-v2-receipt/1", request_id=rid, task_id=tid,
                      status=status, progress=progress)


def ledger(path):
    db = sqlite3.connect(path, timeout=2)
    db.execute("CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY, spec TEXT UNIQUE, "
               "estimate INTEGER, held INTEGER, task TEXT UNIQUE, pending INTEGER)")
    return db


def approval(job):
    return f"SEND {job[0]} {job[2]} CAPPED"


def review_clock():
    # Include sleep on systems whose monotonic clock stops during suspension.
    return time.monotonic(), time.time()


def recheck(started, source, reviewed):
    require(proposal(source) == reviewed, "Proposal changed. Reopen and review it before submission.")
    require(all(0 <= now - then <= APPROVAL_SECONDS for now, then in zip(review_clock(), started, strict=True)),
            "Confirmation expired. Review the proposal and current price again.")


def submit(db, job, caps, key, job_limit, total_limit, confirm, *, source, reviewed, started=None):
    rid, body, cost, spec = job
    require(job in reviewed[0] and caps == reviewed[1], "Select the exact reviewed request.")
    require(whole(job_limit, cost) and whole(total_limit, cost),
            "Set both independent Meshy limits to cover this job.")
    print("One mesh only. Verify the current price and a dedicated key capped for this job in Meshy.")
    print("No per-request price guarantee. Key limits cannot be read from the balance.")
    expected = approval(job)
    if started is None:
        started = review_clock()
    require(confirm(f"Type {expected} within {APPROVAL_SECONDS} seconds to authorize this request and confirm the key cap\n") == expected,
            "No submission approved.")
    recheck(started, source, reviewed)
    with db:
        # Serialize reservation and fresh balance check across local terminal processes.
        db.execute("BEGIN IMMEDIATE")
        held, pending, excess = db.execute(
            "SELECT coalesce(sum(held),0), coalesce(sum(CASE WHEN pending THEN held ELSE 0 END),0), "
            "count(CASE WHEN held>estimate THEN 1 END) FROM jobs").fetchone()
        require(not excess, "Provider consumption exceeded the public price. Stop and review pricing.")
        require(held + cost <= total_limit, "Local cumulative Meshy limit reached.")
        require(not db.execute("SELECT 1 FROM jobs WHERE id=? OR spec=?", (rid, spec)).fetchone(),
                "Already reserved. Check status or reconcile the existing request.")
        require(balance(key) >= caps["reserve"] + pending + cost, "Insufficient balance after reserve.")
        recheck(started, source, reviewed)
        db.execute("INSERT INTO jobs VALUES (?, ?, ?, ?, NULL, 1)", (rid, spec, cost, cost))
    # A crash or ambiguous POST leaves an outstanding reservation. Never replay it.
    try:
        created = fetch(API, "/openapi/v2/text-to-3d", key, body)
        tid = identifier(created.get("id"))
        print("Meshy task", tid)
        paid = created.get("consumed_credits")
        require(paid is None or whole(paid))
        with db:
            row = db.execute("UPDATE jobs SET task=?,held=? WHERE id=? AND task IS NULL",
                             (tid, max(cost, paid or 0), rid))
            require(row.rowcount == 1)
        return tid
    except Exception:
        raise Stop("Submission uncertain. Reservation retained. Check Meshy before using status --recover-task.") from None


def save(prefix, data, folder=Path(".")):
    name = prefix + "-" + uuid.uuid4().hex
    if isinstance(data, bytes):
        path = folder / (name + ".glb")
    else:
        path = folder / (name + ".json")
        data = json.dumps(data).encode()
    with path.open("xb") as f:
        f.write(data)
    print("Saved", path.name)
    return path


def verify_key(key):
    require(re.fullmatch(r"msy_[A-Za-z0-9_-]{12,180}", key), "Expected a Meshy API key.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("action", choices=["inspect", "ledger", "balance", "submit", "status", "download"])
    parser.add_argument("proposal", nargs="?", type=Path)
    parser.add_argument("--online", action="store_true")
    parser.add_argument("--item", type=int)
    parser.add_argument("--job-credits", type=int, default=0)
    parser.add_argument("--total-credits", type=int, default=0)
    parser.add_argument("--recover-task")
    args = parser.parse_args()
    if args.action not in ("ledger", "balance"):
        require(args.proposal, "Choose an exported proposal.")
        jobs, caps = proposal(args.proposal)
        print("Meshy planning limits", caps, "Estimated credits", sum(j[2] for j in jobs))
        if args.action == "inspect":
            for index, (rid, body, cost, _) in enumerate(jobs, 1):
                print(index, rid, cost, "credits", json.dumps(body))
            return
        require(whole(args.item, 1, len(jobs)), "Choose one item number from inspect.")
        job = jobs[args.item - 1]
        print("Selected", job[0], job[2], "estimated credits", json.dumps(job[1]))
    if args.action != "ledger":
        require(args.online and sys.stdin.isatty() and sys.stdout.isatty(),
                "Use --online only from an interactive private terminal.")
        require(not args.recover_task or args.action == "status")
        print("Connecting to api.meshy.ai for", args.action)
        if args.action == "submit":
            print("Independent job and cumulative limits", args.job_credits, args.total_credits)
        with warnings.catch_warnings():
            warnings.simplefilter("error", getpass.GetPassWarning)
            key = getpass.getpass("Dedicated Meshy API key (hidden, this session only) ")
        verify_key(key)
        if args.action == "balance":
            save("mesh-prices", {"balance": balance(key), "prices": {"geometry": PRICES},
                                 "source": "API v2 balance and local public mesh-only price table"})
            return
    folder = Path.home() / ".agent-harness-meshy"
    folder.mkdir(mode=0o700, exist_ok=True)
    with closing(ledger(folder / "reservations.sqlite")) as db:
        if args.action == "ledger":
            for row in db.execute("SELECT id, estimate, held, task, pending FROM jobs ORDER BY rowid"):
                print("Request | estimate | held | task | pending debit", json.dumps(row))
        elif args.action == "submit":
            submit(db, job, caps, key, args.job_credits, args.total_credits, input,
                   source=args.proposal, reviewed=(jobs, caps))
        else:
            task, receipt = review(db, job, key, args.recover_task)
            save("mesh-task", receipt)
            if args.action == "download":
                save("mesh-model", asset_bytes(task))


if __name__ == "__main__":
    try:
        main()
    except Stop as reason:
        sys.exit(str(reason))
    except (Exception, KeyboardInterrupt):
        sys.exit("Stopped. Inspect the local ledger before trying again. No automatic retry.")
