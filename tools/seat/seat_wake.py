#!/usr/bin/env python3
"""
seat_wake.py: wait until a peer posts something for this seat on the org exchange, then return.

SEAT-WAKE (process rules, 2026-11-29). A seat used to check the exchange on a fixed timer, and most
checks found nothing: a whole session turn each. Run this instead, in the background, and act when
it returns:

    python3 tools/seat/seat_wake.py                 # returns on a post for this seat, or after 1 h
    python3 tools/seat/seat_wake.py --wake any      # returns on any peer post

In Claude Code, run it as a background command: its exit wakes the session, which then runs
`null exchange sync; null attend --verbose` as before, and starts this again.

How it works. The null daemon fetches the exchange as soon as a peer's doorbell rings, so new
posts appear in the local clone (`~/.null/exchange/streams/<writer>.jsonl`) within seconds. This
watches those files and keeps its OWN position per stream (`--state`). It never reads or moves
`null attend`'s cursor: one cursor, one consumer (see the doorbell skill). Every `--sync-every`
seconds it also runs `null exchange sync` itself, in case the daemon is down; a fetch is cheap,
a session turn is not.

A post is for this seat when its `to` names the seat (persona or stream), its message or subject
names it as a heading or a name ("TALOS:", "TALOS ->", "a note to Talos"; not a lowercase
"talos"), or it replies to one of the seat's own posts (`in_reply_to` / `reply_to` naming its id or
seq). A `cc` alone does not wake the seat: it is listed with the next wake. The seat's own stream is
never read for wake-ups.

Output: one line per new post (`MINE` or `----`, writer, time, kind, the start of the message),
then `WAKE mine=N others=M` (exit 0), or after `--timeout` `WAKE fallback mine=0 others=M`
(exit 3). Exit 2 on bad input. The first run on a machine records where the streams stand and
wakes for nothing older.
"""

import argparse
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time


def persona_of(stream):
    """`legion5-6bc8ef.talos` -> `talos`."""
    return stream.rsplit(".", 1)[-1].lower()


def own_stream_from_null():
    """The seat's stream, as `null exchange status` names it, or None."""
    if not shutil.which("null"):
        return None
    try:
        out = subprocess.run(["null", "exchange", "status"], capture_output=True, text=True, timeout=60).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    m = re.search(r"own stream:\s*(\S+)", out)
    return m.group(1) if m else None


def streams(exchange):
    return sorted((pathlib.Path(exchange) / "streams").glob("*.jsonl"))


def initial_state(exchange, own_stream):
    """Every peer stream's current size: nothing already there wakes the seat."""
    return {p.stem: p.stat().st_size for p in streams(exchange) if p.stem != own_stream}


def scan(exchange, own_stream, state):
    """Peer posts completed since `state` (byte offsets per stream), and the new state. A line
    without its newline yet is left for the next scan; a stream not in `state` is read whole."""
    new = []
    state = dict(state)
    for path in streams(exchange):
        name = path.stem
        if name == own_stream:
            continue
        start = state.get(name, 0)
        size = path.stat().st_size
        if size < start:  # rewritten (a reset clone): read it again
            start = 0
        if size == start:
            continue
        with open(path, "rb") as f:
            f.seek(start)
            chunk = f.read(size - start)
        end = chunk.rfind(b"\n")
        if end < 0:
            continue
        for line in chunk[: end + 1].splitlines():
            if not line.strip():
                continue
            try:
                new.append(json.loads(line))
            except ValueError:
                continue
        state[name] = start + end + 1
    new.sort(key=lambda e: (e.get("ts") or "", e.get("seq") or 0))
    return new, state


def own_refs(exchange, own_stream):
    """The ids and seqs of the seat's own posts, which a reply names."""
    refs = {"ids": set(), "seqs": set()}
    path = pathlib.Path(exchange) / "streams" / (own_stream + ".jsonl")
    if path.exists():
        with open(path) as f:
            for line in f:
                try:
                    e = json.loads(line)
                except ValueError:
                    continue
                if e.get("id"):
                    refs["ids"].add(e["id"])
                if isinstance(e.get("seq"), int):
                    refs["seqs"].add(e["seq"])
    return refs


def _names(value):
    if isinstance(value, str):
        return [value]
    if isinstance(value, (list, tuple)):
        return [v for v in value if isinstance(v, str)]
    return []


def _replies_to(value, own):
    for v in value if isinstance(value, list) else [value]:
        if isinstance(v, str) and v in own["ids"]:
            return True
        if isinstance(v, int) and not isinstance(v, bool) and v in own["seqs"]:
            return True
        if isinstance(v, dict) and (v.get("id") in own["ids"] or v.get("seq") in own["seqs"]):
            return True
    return False


def is_for_seat(entry, persona, own):
    data = entry.get("data")
    if not isinstance(data, dict):
        return False
    persona = persona.lower()
    for name in _names(data.get("to")):
        name = name.lower()
        if name == persona or persona_of(name) == persona:
            return True
    heading = re.compile(
        r"(?<![A-Za-z])(?:" + re.escape(persona.upper()) + "|" + re.escape(persona.capitalize()) + r")(?![A-Za-z])"
    )
    for field in ("message", "subject"):
        text = data.get(field)
        if isinstance(text, str) and heading.search(text):
            return True
    return any(_replies_to(data.get(k), own) for k in ("in_reply_to", "reply_to") if k in data)


def line_for(entry, mine):
    data = entry.get("data") if isinstance(entry.get("data"), dict) else {}
    text = data.get("subject") or data.get("message") or ""
    text = " ".join(str(text).split())[:160]
    writer = persona_of(entry.get("writer") or "?")
    return "%s %-10s %s %-10s %s" % ("MINE" if mine else "----", writer, (entry.get("ts") or "")[:19], entry.get("kind") or "", text)


def load_state(path):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def save_state(path, state):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    with open(tmp, "w") as f:
        json.dump(state, f)
    os.replace(tmp, path)


def main(argv=None):
    home = pathlib.Path.home() / ".null"
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--exchange", default=str(home / "exchange"), help="the local exchange clone")
    parser.add_argument("--own-stream", help="this seat's stream (default: from `null exchange status`)")
    parser.add_argument("--persona", help="this seat's name (default: the own stream's last part)")
    parser.add_argument("--state", default=str(home / "seat_wake_state.json"), help="this tool's positions")
    parser.add_argument("--wake", choices=("mine", "any"), default="mine")
    parser.add_argument("--timeout", type=float, default=3600, help="seconds before the fallback return")
    parser.add_argument("--poll", type=float, default=2.0, help="seconds between looks at the clone")
    parser.add_argument("--sync-every", type=float, default=600, help="seconds between `null exchange sync` (0: never)")
    args = parser.parse_args(argv)

    own_stream = args.own_stream or own_stream_from_null()
    if not own_stream:
        print("seat_wake.py: no --own-stream and `null exchange status` named none", file=sys.stderr)
        return 2
    if not (pathlib.Path(args.exchange) / "streams").is_dir():
        print("seat_wake.py: no streams/ under %s" % args.exchange, file=sys.stderr)
        return 2
    persona = (args.persona or persona_of(own_stream)).lower()

    state = load_state(args.state)
    if state is None:
        state = initial_state(args.exchange, own_stream)
        save_state(args.state, state)
    started = time.monotonic()
    last_sync = started
    seen_mine, seen_others = [], []
    while True:
        new, state = scan(args.exchange, own_stream, state)
        if new:
            own = own_refs(args.exchange, own_stream)
            for e in new:
                (seen_mine if is_for_seat(e, persona, own) else seen_others).append(e)
        save_state(args.state, state)
        if seen_mine or (args.wake == "any" and seen_others):
            reason = ""
            break
        now = time.monotonic()
        if now - started >= args.timeout:
            reason = "fallback "
            break
        if args.sync_every > 0 and now - last_sync >= args.sync_every and shutil.which("null"):
            try:
                subprocess.run(["null", "exchange", "sync"], capture_output=True, timeout=120)
            except (OSError, subprocess.SubprocessError):
                pass
            last_sync = time.monotonic()
        time.sleep(args.poll)
    mine_ids = {id(e) for e in seen_mine}
    for e in sorted(seen_mine + seen_others, key=lambda e: (e.get("ts") or "", e.get("seq") or 0)):
        print(line_for(e, id(e) in mine_ids))
    print("WAKE %smine=%d others=%d" % (reason, len(seen_mine), len(seen_others)))
    return 3 if reason else 0


if __name__ == "__main__":
    sys.exit(main())
