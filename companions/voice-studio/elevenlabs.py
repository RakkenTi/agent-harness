"""Optional terminal companion. Only an interactive --online run can contact ElevenLabs."""
import argparse
import getpass
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import ssl
import sys
import time
import warnings
from urllib.parse import urlencode


HOST = "api.elevenlabs.io"
SPEECH = "eleven_multilingual_v2"
EFFECT = "eleven_text_to_sound_v3"
SUBSCRIPTION = "/v1/user/subscription"
FORMAT = "?output_format=mp3_44100_128"
ID = re.compile(r"[A-Za-z0-9_-]{1,96}")
SECRET = re.compile(r"\b(?:sk[-_][\w-]{12,}|bearer\s+\S+|(?:xi-)?api[-_ ]?key\s*[:=]|authorization\s*:)", re.I)


class Refused(Exception):
    pass


def check(ok, message="Unexpected or missing provider information."):
    if not ok:
        raise Refused(message)


def unique(pairs):
    obj = dict(pairs)
    check(len(obj) == len(pairs), "Duplicate JSON fields.")
    return obj


def decode(raw):
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique,
                      parse_constant=lambda _: check(False, "Invalid JSON number."))


def valid_text(value, limit):
    return (type(value) is str and 0 < len(value) <= limit and value.strip()
            and all(c.isprintable() or c == "\n" for c in value) and not SECRET.search(value))


def request_for(doc):
    check(type(doc) is dict and set(doc) == {"format", "id", "voice", "seconds", "text"}
          and doc["format"] == "voice-cue/1" and type(doc["id"]) is str
          and re.fullmatch("[a-f0-9]{32}", doc["id"]), "Export a single current cue from Voice Studio.")
    text, voice, seconds = doc["text"], doc["voice"], doc["seconds"]
    check(valid_text(text, 4000), "Remove control characters or possible credentials from the cue.")
    # Keep browser, chat and native planning consistent for non-BMP text.
    units = len(text.encode("utf-16-le")) // 2
    check(units <= 4000, "Use a cue of at most 4000 UTF-16 units.")
    if voice is None:
        check(type(seconds) in (float, int) and 0.5 <= seconds <= 30 and int(seconds*10) == seconds*10
              and units <= 450, "Use an effect of 0.5–30 seconds and at most 450 UTF-16 units.")
        return ("/v1/sound-generation" + FORMAT,
                {"model_id": EFFECT, "text": text, "duration_seconds": seconds}, int(seconds*10)*4)
    check(type(voice) is str and ID.fullmatch(voice) and not SECRET.search(voice)
          and seconds is None, "Invalid speech voice or duration.")
    return ("/v1/text-to-speech/" + voice + FORMAT,
            {"model_id": SPEECH, "text": text}, units)


def read_cue(path):
    check(path is not None and path.suffix.lower() == ".json", "Choose a local cue JSON.")
    path = path.absolute()
    check(not path.drive.startswith("\\") and ".." not in path.parts, "Choose a local path.")
    if os.name == "nt":
        import ctypes
        check(ctypes.windll.kernel32.GetDriveTypeW(path.anchor) == 3, "Choose a local fixed drive.")
    for item in [*reversed(path.parents), path]:
        check(not item.is_symlink() and not getattr(item.lstat(), "st_file_attributes", 0) & 0x400,
              "Choose a local cue without links.")
    check(path.is_file(), "Choose an ordinary file.")
    with path.open("rb") as handle:
        raw = handle.read(65537)
    check(len(raw) <= 65536, "Cue exceeds 64 KiB.")
    doc = decode(raw)
    request_for(doc)
    return doc, hashlib.sha256(raw).hexdigest()


def connect():
    check(sys.stdin.isatty() and sys.stdout.isatty() and sys.stderr.isatty(),
          "Run in an interactive terminal without redirection.")
    check(input("Type CONNECT to contact api.elevenlabs.io for account or voice checks: ") == "CONNECT",
          "Cancelled before connecting.")
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        key = getpass.getpass("Restricted ElevenLabs API key (hidden, this run only): ")
    return client(key)


def client(key):
    """Create a one-operation client from a key entered in a private prompt."""
    check(re.fullmatch(r"[a-zA-Z0-9_-]{16,256}", key), "Check the API key format.")
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_default_certs()

    def call(path, payload=None):
        # One fixed TLS host. No redirects, proxy discovery or automatic retries.
        audio = payload is not None
        conn = http.client.HTTPSConnection(HOST, timeout=45 if audio else 12, context=context)
        try:
            headers = {"xi-api-key": key, "Accept": "audio/mpeg" if audio else "application/json"}
            body = None
            if audio:
                body = json.dumps(payload, ensure_ascii=False).encode()
                headers["Content-Type"] = "application/json"
            conn.request("POST" if audio else "GET", path, body, headers)
            response = conn.getresponse()
            check(response.status == 200, f"Provider declined or failed the request (HTTP {response.status}).")
            mime = response.headers.get_content_type()
            check(mime == headers["Accept"], "Unexpected response type.")
            limit = (32 if audio else 4) * 1024 * 1024
            raw = response.read(limit + 1)
            length = response.getheader("Content-Length")
            check(len(raw) <= limit and (length is None or str(len(raw)) == length),
                  "Incomplete or oversized provider response.")
            if audio:
                return raw, response.getheader("character-cost")
            return decode(raw)
        finally:
            conn.close()
    return call


def balance(data):
    check(type(data) is dict)
    used, limit = data.get("character_count"), data.get("character_limit")
    check(all(type(n) is int and 0 <= n < 2**53 for n in (used, limit)), "Balance unavailable.")
    return used, limit, max(0, limit-used)


def account(data, estimate):
    used, limit, left = balance(data)
    tier = data.get("tier")
    lock = data.get("max_credit_limit_extension")
    check(tier in ("free", "starter", "creator", "pro", "scale", "business")
          and data.get("status") in ("active", "free")
          and type(lock) is int and lock == 0 and data.get("allowed_to_extend_character_limit") is False,
          "Require an active standard plan with verified disabled overages.")
    check(left >= estimate, "Insufficient included credits for this estimate.")
    return tier, used, limit, left


def check_voice(call, voice, tier, estimate, report=print):
    item = call("/v1/voices/" + voice)
    check(type(item) is dict and item.get("voice_id") == voice and item.get("category") == "premade"
          and item.get("sharing") is None and item.get("is_legacy", False) is False,
          "Only accessible, standard premade voices are supported.")
    tiers = item.get("available_for_tiers", [])
    check(type(tiers) is list and (not tiers or tier in tiers), "Voice unavailable for this plan.")
    models = call("/v1/models")
    check(type(models) is list)
    match = [m for m in models if type(m) is dict and m.get("model_id") == SPEECH]
    check(len(match) == 1 and match[0].get("can_do_text_to_speech") is True
          and match[0].get("requires_alpha_access", False) is False, "Speech model unavailable.")
    model = match[0]
    maximum = model.get("maximum_text_length_per_request")
    rates = model.get("model_rates")
    check(type(maximum) is int and maximum >= estimate and type(rates) is dict
          and all(type(x) in (float, int) and x == 1 for x in
                  [rates.get("character_cost_multiplier"), rates.get("cost_discount_multiplier", 1)]),
          "Standard speech rate or input limit could not be verified.")
    name = item.get("name")
    label = name if valid_text(name, 150) else voice
    report("Premade voice " + ascii(label))
    return label


def catalog(call, ask, report=print):
    voices = {}
    query = {"page_size": 100, "include_custom_rates": "false", "category": "premade"}
    for page in range(5):
        reply = call("/v2/voices?" + urlencode(query))
        check(type(reply) is dict and type(reply.get("voices")) is list)
        for item in reply["voices"]:
            check(type(item) is dict)
            voice, name = item.get("voice_id"), item.get("name")
            if (item.get("category") == "premade" and type(voice) is str and ID.fullmatch(voice)
                    and not SECRET.search(voice) and valid_text(name, 150)):
                voices[voice] = {"voice_id": voice, "name": name}
                report(voice + " " + ascii(name))
            if len(voices) == 500:
                break
        if reply.get("has_more") is not True or len(voices) >= 500 or page == 4:
            break
        if ask("Type NEXT to read another page, or Enter to finish: ") != "NEXT":
            break
        token = reply.get("next_page_token")
        check(type(token) is str and 0 < len(token) <= 1024)
        query["next_page_token"] = token
    check(voices, "No eligible premade voices returned.")
    return {"voices": list(voices.values())}


def write(path, data):
    raw = json.dumps(data, ensure_ascii=False, indent=2).encode()
    with path.open("xb") as handle:
        handle.write(raw)
    return hashlib.sha256(raw).hexdigest()


def describe(doc):
    path, payload, estimate = request_for(doc)
    print("One MP3 request to", path)
    print(json.dumps(payload, ensure_ascii=True, indent=2))
    print(f"Estimated {estimate} credits. Standard pricing assumption, not a guaranteed quote.")
    print("Review provider rates and key quota first. ElevenLabs may retain the request.")
    return path, payload, estimate


def generate(call, source, reviewed, cap, ask, report=print):
    doc, digest = reviewed
    path, payload, estimate = request_for(doc)
    check(type(cap) is int and 0 < estimate <= cap <= 4000, "Set an explicit estimate cap of 1–4000 credits.")
    folder = source.parent / ("take-" + doc["id"])
    check(not folder.exists(), "This cue was already attempted. Check history before exporting a new cue.")
    snapshot = account(call(SUBSCRIPTION), estimate)
    if doc["voice"] is not None:
        voice_label = check_voice(call, doc["voice"], snapshot[0], estimate, report)
    report(f"Plan {snapshot[0]}, {snapshot[3]} credits remaining, overages disabled.")
    report(f"Estimated {estimate} credits. Your {cap} credit estimate cap cannot enforce the final charge.")
    phrase = f"GENERATE {estimate} {secrets.token_hex(3)}"
    started, wall = time.monotonic(), time.time()

    def fresh():
        # Sleep can suspend one clock. Never keep a confirmation after a
        # wall-clock regression or an extended verification round trip.
        check(0 <= time.monotonic() - started <= 90 and 0 <= time.time() - wall <= 90,
              "Confirmation expired. No generation request sent.")

    check(ask(f"Confirm rights, sharing and one credit-consuming attempt. Type {phrase}: ") == phrase,
          "Cancelled. No audio request sent.")
    fresh()
    if doc["voice"] is not None:
        check(check_voice(call, doc["voice"], snapshot[0], estimate, lambda _: None) == voice_label,
              "The selected voice changed. Review it again.")
    check(account(call(SUBSCRIPTION), estimate) == snapshot and read_cue(source) == reviewed,
          "Balance or cue changed. Review again.")
    fresh()
    folder.mkdir(mode=0o700)
    attempt = write(folder / "attempt.json", {"sourceSha256": digest, "model": payload["model_id"],
                    "estimatedCredits": estimate, "estimateCap": cap, "startedUnix": int(time.time()),
                    "attemptId": secrets.token_hex(16)})
    try:
        raw, actual = call(path, payload)
        check(32 <= len(raw) <= 32*1024*1024 and
              (raw.startswith(b"ID3") or raw[0] == 255 and raw[1] & 224 == 224))
        with (folder / "take.mp3").open("xb") as out:
            out.write(raw)
        cost = int(actual) if type(actual) is str and re.fullmatch("[0-9]{1,10}", actual) else None
        write(folder / "receipt.json", {"audioSha256": hashlib.sha256(raw).hexdigest(),
                                       "reportedCredits": cost, "attemptSha256": attempt})
    except (Exception, KeyboardInterrupt):
        raise Refused("Attempt recorded. Cost or output uncertain. Check the take folder and provider history before retrying.") from None
    report("Provider-reported cost " + (str(cost) if cost is not None else "unknown"))
    if cost is None or cost > estimate:
        report("Review the provider history and current rates before requesting another take.")
    report("Use Attach take with " + folder.name + "/take.mp3")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("operation", choices=["voices", "balance", "review", "generate"])
    parser.add_argument("cue", type=Path, nargs="?")
    parser.add_argument("--online", action="store_true")
    parser.add_argument("--max-estimate", type=int)
    args = parser.parse_args()
    if args.operation in ("review", "generate"):
        reviewed = read_cue(args.cue)
        _, _, estimate = describe(reviewed[0])
        if args.operation == "review":
            return
        check(args.max_estimate is not None and estimate <= args.max_estimate <= 4000,
              "Provide --max-estimate covering this attempt, at most 4000.")
    else:
        check(args.cue is None and args.max_estimate is None, "Do not supply a cue for this operation.")
    check(args.online, "Offline. Use --online only for an intentional provider connection.")
    call = connect()
    if args.operation == "balance":
        used, limit, remaining = balance(call(SUBSCRIPTION))
        print(f"Subscription snapshot: {used} used of {limit}, {remaining} remaining.")
        if input("Type SAVE to save only the counts in this folder: ") == "SAVE":
            name = "balance-" + secrets.token_hex(5) + ".json"
            write(Path(name), {"character_count": used, "character_limit": limit})
            print("Read subscription snapshot with", name)
    elif args.operation == "voices":
        data = catalog(call, input)
        if input("Type SAVE to save only the names and IDs in this folder: ") == "SAVE":
            name = "voices-" + secrets.token_hex(5) + ".json"
            write(Path(name), data)
            print("Import voice list with", name)
    else:
        generate(call, args.cue, reviewed, args.max_estimate, input)


if __name__ == "__main__":
    try:
        main()
    except Refused as error:
        sys.exit(str(error))
    except (Exception, KeyboardInterrupt):
        sys.exit("Stopped. Check local input, terminal privacy, provider access and account history. No automatic retry.")
