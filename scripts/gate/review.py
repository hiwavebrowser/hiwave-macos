"""Preflight review checks (rule 10, rule 8): a member must not be a draft, and must carry an R1 CLEAR on its
current head or on an ancestor head it was merged from. Each has a per-member override in the batch config
(`allow_draft = true`, `allow_no_r1 = true`).

An R1 verdict is an APPROVED review, or a review or PR comment whose first line reads like
"**Prometheus R1: CLEAR WITH NITS** @ `abc1234`", "**Atlas delta R1: CLEAR**", "### R1 Review: CLEAR" or
"**R1: HOLD** ...". A review's head is its commit; a comment's head is the first sha it names (a comment that
names none does not count). The latest verdict on the head or an ancestor decides: CLEAR passes, HOLD fails.
"""
from __future__ import annotations

import json
import re
import subprocess

VERDICT = re.compile(r"^(?:[A-Za-z]+\s+)?(?:delta\s+)?R1\b[^\n]{0,40}?\b(CLEAR|HOLD)\b", re.I)
SHA = re.compile(r"\b([0-9a-f]{7,40})\b")


def first_line(body: str) -> str:
    line = (body or "").strip().splitlines()[0] if (body or "").strip() else ""
    return re.sub(r"^[#*\s>]+", "", line).replace("*", "").strip()


def verdicts(pr: dict) -> list[tuple[str, str, str | None]]:
    """[(time, CLEAR|HOLD, sha or None)] from a `gh pr view --json reviews,comments` document."""
    out = []
    for r in pr.get("reviews") or []:
        sha = (r.get("commit") or {}).get("oid")
        if (r.get("state") or "").upper() == "APPROVED":
            out.append((r.get("submittedAt") or "", "CLEAR", sha))
            continue
        m = VERDICT.match(first_line(r.get("body")))
        if m:
            out.append((r.get("submittedAt") or "", m.group(1).upper(), sha))
    for c in pr.get("comments") or []:
        m = VERDICT.match(first_line(c.get("body")))
        if m:
            s = SHA.search(c.get("body") or "")
            out.append((c.get("createdAt") or "", m.group(1).upper(), s.group(1) if s else None))
    return sorted(out)


def r1_ok(pr: dict, head: str, is_ancestor) -> tuple[bool, str]:
    """(ok, why). `is_ancestor(sha, head)` says whether `sha` (possibly short) is `head` or an ancestor of it."""
    on = [(t, v, s) for t, v, s in verdicts(pr) if s and (head.startswith(s) or is_ancestor(s, head))]
    if not on:
        return False, "no R1 verdict on %s or an ancestor head" % head[:8]
    t, v, s = on[-1]
    return (v == "CLEAR"), "latest R1 %s @ %s (%s)" % (v, s[:8], t)


def gh_review_doc(n: int) -> dict:
    out = subprocess.run(["gh", "pr", "view", str(n), "-R", "hiwavebrowser/hiwave-macos", "--json", "isDraft,reviews,comments"],
                         capture_output=True, text=True)
    if out.returncode:
        raise RuntimeError("gh pr view %d (reviews): %s" % (n, out.stderr.strip()[:200]))
    return json.loads(out.stdout)


def check(member, doc: dict, is_ancestor) -> list[str]:
    probs = []
    if doc.get("isDraft") and not getattr(member, "allow_draft", False):
        probs.append("#%d is still a draft (rule 10: the author un-drafts it; `allow_draft = true` overrides)" % member.pr)
    if not getattr(member, "allow_no_r1", False):
        ok, why = r1_ok(doc, member.head, is_ancestor)
        if not ok:
            probs.append("#%d has no R1 CLEAR on its head: %s (`allow_no_r1 = true` overrides)" % (member.pr, why))
    return probs
