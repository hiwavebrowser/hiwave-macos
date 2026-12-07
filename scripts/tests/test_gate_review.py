#!/usr/bin/env python3
"""Preflight review checks in the gate tool (scripts/gate/review.py): a draft member and a member with no R1
CLEAR on its head (or an ancestor head) are refused, each with a per-member override; the real-window HID stop
names the window over the click point.

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_gate_review.py
"""
import sys
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import config  # noqa: E402
import review  # noqa: E402
import stages  # noqa: E402

HEAD, OLD, OTHER = "a0208361c888652487ea344e94030d789f562166", "1fe52f8a" + "0" * 32, "9" * 40
ANCESTORS = {OLD}
anc = lambda s, h: any(a.startswith(s) for a in ANCESTORS) and h == HEAD


def member(extra=""):
    return config.parse('number = 1\nbase = "%s"\nbase_tree = "%s"\nworktree = "/x"\n[[member]]\npr = 7\nhead = "%s"\n%s'
                        % ("a" * 40, "b" * 40, HEAD, extra)).members[0]


def comment(body, t="2026-12-01T10:00:00Z"):
    return {"body": body, "createdAt": t}


def rev(body, sha, t="2026-12-01T10:00:00Z", state="COMMENTED"):
    return {"body": body, "commit": {"oid": sha}, "submittedAt": t, "state": state}


class Verdicts(unittest.TestCase):
    def test_the_seats_verdict_lines_are_read(self):
        for line in ("**Prometheus R1: CLEAR WITH NITS** @ `a0208361`", "**Atlas delta R1: CLEAR** @ `a0208361`",
                     "### R1 Review: CLEAR", "**Pollux Delta R1: CLEAR** @ `a0208361` (headRefOid: ...)",
                     "**R1: HOLD** at the current head (Talos)"):
            self.assertTrue(review.VERDICT.match(review.first_line(line)), line)
        for line in ("R2-STAMP: PASS @ a0208361", "Thanks, the R1 was right", "**Re: R1 HOLD (dictionary-mode holder).**"):
            self.assertFalse(review.VERDICT.match(review.first_line(line)), line)

    def test_a_review_whose_first_line_is_a_bare_verdict_at_a_sha_is_read(self):
        # Prometheus's GitHub reviews open with the verdict alone ("CLEAR WITH NITS @ bb9c5e16c",
        # "delta CLEAR @ ddeee938e"); batches 173 and 174 needed allow_no_r1 because these were not read.
        for body in ("CLEAR WITH NITS @ a0208361c\n\nR1 on the draft.", "CLEAR @ a0208361\n\nDelta R1 since x.",
                     "delta CLEAR @ `a0208361`", "**HOLD** @ a0208361 - see below"):
            got = review.verdicts({"reviews": [rev(body, HEAD)]})
            self.assertEqual(len(got), 1, body)
        self.assertTrue(review.r1_ok({"reviews": [rev("CLEAR WITH NITS @ a0208361c\n\nbody", HEAD)]}, HEAD, anc)[0])
        self.assertFalse(review.r1_ok({"reviews": [rev("HOLD @ a0208361\n\nbody", HEAD)]}, HEAD, anc)[0])
        # Bare verdicts count only in reviews, and only with "@ <sha>": a PR comment or a sentence does not.
        for doc in ({"comments": [comment("CLEAR @ a0208361")]},
                    {"reviews": [rev("Clear enough to me, but wait for R1", HEAD)]},
                    {"reviews": [rev("CLEAR", HEAD)]}):
            self.assertEqual(review.verdicts(doc), [], doc)

    def test_an_r1_clear_on_the_head_or_an_ancestor_passes(self):
        self.assertTrue(review.r1_ok({"comments": [comment("**Atlas R1: CLEAR** @ `a0208361`")]}, HEAD, anc)[0])
        self.assertTrue(review.r1_ok({"reviews": [rev("lgtm", HEAD, state="APPROVED")]}, HEAD, anc)[0])

    def test_an_older_head_counts_only_when_every_later_commit_is_a_develop_merge(self):
        doc = {"reviews": [rev("**R1: CLEAR** at the current head (Talos)", OLD)]}
        ok, why = review.r1_ok(doc, HEAD, anc, develop_merge=lambda c: True, after=lambda s, h: ["m1", "m2"])
        self.assertTrue(ok, why)
        ok, why = review.r1_ok(doc, HEAD, anc, develop_merge=lambda c: c != "code", after=lambda s, h: ["m1", "code"])
        self.assertFalse(ok)
        self.assertIn("older head", why)

    def test_block_and_changes_requested_fail(self):
        for d in ({"reviews": [rev("**R1: BLOCK** at the current head", HEAD, "2026-12-01T11:00:00Z")]},
                  {"reviews": [rev("needs work", HEAD, "2026-12-01T11:00:00Z", state="CHANGES_REQUESTED")]}):
            d["comments"] = [comment("**Atlas R1: CLEAR** @ `a0208361`", "2026-12-01T09:00:00Z")]
            self.assertFalse(review.r1_ok(d, HEAD, anc)[0], d)

    def test_a_comment_sha_is_taken_after_at_and_a_number_is_not_a_sha(self):
        self.assertEqual(review.comment_sha("**Atlas R1: CLEAR** (delta from 6129054890) @ `a0208361`"), "a0208361")
        self.assertEqual(review.comment_sha("R1 CLEAR, review 6129054890, head a0208361c8"), "a0208361c8")
        self.assertIsNone(review.comment_sha("R1 CLEAR, review 6129054890"))

    def test_no_verdict_a_verdict_on_another_head_or_without_a_sha_fails(self):
        self.assertFalse(review.r1_ok({}, HEAD, anc)[0])
        self.assertFalse(review.r1_ok({"comments": [comment("**Atlas R1: CLEAR** @ `%s`" % OTHER[:8])]}, HEAD, anc)[0])
        self.assertFalse(review.r1_ok({"comments": [comment("**Atlas R1: CLEAR**, looks good")]}, HEAD, anc)[0])

    def test_the_latest_verdict_decides(self):
        doc = {"comments": [comment("**Atlas R1: CLEAR** @ `1fe52f8a`", "2026-12-01T09:00:00Z")],
               "reviews": [rev("**Talos R1: HOLD** at the current head", HEAD, "2026-12-01T11:00:00Z")]}
        ok, why = review.r1_ok(doc, HEAD, anc)
        self.assertFalse(ok)
        self.assertIn("HOLD", why)


class Check(unittest.TestCase):
    def test_a_draft_and_a_member_without_r1_are_refused_unless_overridden(self):
        probs = review.check(member(), {"isDraft": True}, anc)
        self.assertEqual(len(probs), 2)
        self.assertTrue(any("draft" in p for p in probs))
        self.assertTrue(any("no R1 CLEAR" in p for p in probs))
        self.assertEqual(review.check(member("allow_draft = true\nallow_no_r1 = true"), {"isDraft": True}, anc), [])
        ok_doc = {"isDraft": False, "comments": [comment("**Prometheus R1: CLEAR** @ `a0208361`")]}
        self.assertEqual(review.check(member(), ok_doc, anc), [])


class HidStop(unittest.TestCase):
    def test_a_window_over_the_click_point_is_named(self):
        log = 'PASS x\n  STOP (HID safety): {"at":[1764,457],"error":"another process\'s window is over the point; no event posted","owner":16288,"owner_name":"UserNotificationCenter"}\n'
        r = stages.hid_stop_reason(log)
        self.assertIn("UserNotificationCenter (pid 16288)", r)
        self.assertIn("[1764, 457]", r)
        self.assertNotIn("someone at the machine", r)
        self.assertIn("someone at the machine", stages.hid_stop_reason("  STOP (HID safety): not json\n"))
        self.assertIn("input seen", stages.hid_stop_reason('  STOP (HID safety): {"error":"input seen"}\n'))


if __name__ == "__main__":
    unittest.main()
