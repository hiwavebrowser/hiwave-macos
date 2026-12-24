"""tools/real_window/panels.py: a panel shows when its own words are read in its own place, and only then."""
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "tools" / "real_window"))
import panels  # noqa: E402

SIZE = (1280, 832)


def at(t, x, y):
    return [{"t": t, "x": x, "y": y, "w": 120, "h": 14}]


class Panels(unittest.TestCase):
    side = at("Shield", 48, 170)        # the sidebar's own entry, in every picture
    open_ = side + at("Turn Shield off everywhere", 1060, 245)

    def test_opened_in_its_place_and_closed_again(self):
        self.assertEqual(panels.verdict("shield", self.side, self.open_, self.side, SIZE), "")

    def test_the_sidebars_entry_is_not_the_panel(self):
        self.assertEqual(panels.verdict("shield", self.side, self.side, self.side, SIZE), "it does not show")

    def test_words_in_another_place_are_not_the_panel(self):
        stray = self.side + at("Turn Shield off everywhere", 300, 245)
        self.assertEqual(panels.verdict("shield", self.side, stray, self.side, SIZE), "it shows in the wrong place")

    def test_a_panel_that_stays_or_was_there_before_fails(self):
        self.assertIn("stays", panels.verdict("shield", self.side, self.open_, self.open_, SIZE))
        self.assertIn("before", panels.verdict("shield", self.open_, self.open_, self.side, SIZE))

    def test_the_drawers_list_is_not_the_small_downloads_panel(self):
        drawer = at("RECENT DOWNLOADS", 1088, 243) + at("No downloads yet", 1122, 292)
        self.assertTrue(panels.words_at(drawer, "drawer", SIZE))
        self.assertFalse(panels.words_at(at("No downloads yet", 1122, 292), "drawer", SIZE))


if __name__ == "__main__":
    unittest.main()
