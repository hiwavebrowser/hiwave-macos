"""Does the Back button stay in the tab's own history? tabs.py --app <Chrome | hiwave binary> --out DIR

Our own pages, one colour each; two tabs; the toolbar's Back with the mouse. A row passes when the page that comes is one
this tab has shown, or none came. `now_shows` leaves the picture of the end of each step as <row>.<step>.now.png.
"""
from __future__ import annotations

import argparse
import json
import pathlib
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agree  # noqa: E402
import driver  # noqa: E402

# row: (steps, the page Back should show). A step is a page to type an address for, or what the user does.
ROWS = {
    "first_tab": (["alpha", "bravo", "NEW gamma", "SWITCH bravo", "BACK"], "alpha"),
    "first_tab_nowhere": (["alpha", "NEW gamma", "SWITCH alpha", "BACK"], "alpha"),
    "second_tab": (["alpha", "bravo", "NEW gamma", "BACK"], "gamma or a new tab page"),
    "second_tab_after_switches": (["alpha", "NEW gamma", "bravo", "SWITCH alpha", "SWITCH bravo", "BACK"], "gamma"),
}


class Tabs(agree.Agree):
    def row(self, row):
        steps, want = ROWS[row]
        said = []
        for i, step in enumerate(steps):
            c, name = "%s.%d" % (row, i), step.split()[-1]
            if i == 0:
                if not self.open_url(c, self.pages.url(name)):
                    return None
            elif step.startswith("NEW"):
                self.new_tab(self.pages.url(name))
            elif step.startswith("SWITCH"):
                self.next_tab()
            elif step == "BACK":
                self.hw("click", self.app.proc.pid, *((24, 63) if self.is_chrome else self.BUTTONS["Back"]))
                time.sleep(3)
                said.append("Back -> " + self.now_shows(c))
                continue
            else:
                self.type_address(self.pages.url(name))
            if not self.wait_page(c, name, 8):
                return {"steps": said, "says": "not set up: %s shows %s" % (step, self.now_shows(c)), "want": want}
            said.append("%s: %s" % (step, name))
        got = said[-1].split()[-1]
        ok = got in want or (row == "second_tab" and got not in ("alpha", "bravo"))
        return {"steps": said, "want": want, "says": "ok" if ok else "WRONG PAGE"}


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--app", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--rows", default=",".join(ROWS))
    ap.add_argument("--hwdrive")
    a = ap.parse_args()
    t, table = Tabs(a), {}
    driver.install_stop_signals()
    try:
        for row in a.rows.split(","):
            try:
                table[row] = t.row(row)
            finally:
                t.close_page()
            print("%-26s %s" % (row, json.dumps(table[row])), flush=True)
            (t.out / "tabs.json").write_text(json.dumps(table, indent=1))
        return 0
    except driver.HidUnsafe as e:
        print("STOP", e, flush=True)
        return 3
    finally:
        driver.ignore_stop_signals()
        t.close_page()


if __name__ == "__main__":
    sys.exit(main())
