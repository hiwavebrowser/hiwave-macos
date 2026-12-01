"""test_boa_patches_index.py: the vendored Boa's patch notes are one file each, with a generated index
(PATCHES-SPLIT, 2026-11-30: four PATCHES.md append collisions in 24 h). Runs in CI's script guards and
the gate's scripts stage (pytest scripts/tests) and on its own (python3 <this file>)."""
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import boa_patches_index as idx  # noqa: E402


def boa_dir(tmp, patches_md, files):
    boa = pathlib.Path(tmp)
    (boa / "patches").mkdir()
    (boa / "PATCHES.md").write_text(patches_md)
    for name, text in files.items():
        (boa / "patches" / name).write_text(text)
    return boa


HEAD = "# Vendored boa_engine\n\nIntro.\n\n## The patches\n\n%s\n%%s\n%s\n" % (idx.BEGIN, idx.END)


class Index(unittest.TestCase):
    def test_the_repository_index_is_current_and_every_patch_has_its_own_file(self):
        self.assertEqual(idx.check(), [])

    def test_the_index_is_sorted_by_file_name_and_regenerated_exactly(self):
        with tempfile.TemporaryDirectory() as tmp:
            boa = boa_dir(tmp, HEAD % "", {"zeta.md": "# Patch: z\n", "alpha.md": "# Patch: a\n"})
            lines, problems = idx.index_lines(boa)
            self.assertEqual(problems, [])
            self.assertEqual(lines, ["- [alpha](patches/alpha.md): a", "- [zeta](patches/zeta.md): z"])
            self.assertIn("stale", " ".join(idx.check(boa)))       # the empty index is stale
            (boa / "PATCHES.md").write_text(idx.render((boa / "PATCHES.md").read_text(), lines))
            self.assertEqual(idx.check(boa), [])

    def test_the_index_is_written_with_lf_line_endings_on_every_platform(self):
        # Path.write_text translates "\n" to os.linesep, so on Windows the index came out CRLF
        # (Athena, 2026-12-01). The write must say newline="\n". Checked through the call, since
        # CPython fixes the translation when the file opens and it can't be switched on here.
        with tempfile.TemporaryDirectory() as tmp:
            boa = boa_dir(tmp, HEAD % "", {"alpha.md": "# Patch: a\n"})
            writes = []
            real = pathlib.Path.write_text

            def recording(path, data, *args, **kwargs):
                writes.append((path.name, kwargs.get("newline", args[2] if len(args) > 2 else None)))
                return real(path, data, *args, **kwargs)

            old_boa, pathlib.Path.write_text = idx.BOA, recording
            idx.BOA = boa
            try:
                idx.main([])
            finally:
                idx.BOA, pathlib.Path.write_text = old_boa, real
            self.assertEqual(writes, [("PATCHES.md", "\n")])
            self.assertNotIn(b"\r\n", (boa / "PATCHES.md").read_bytes())

    def test_a_section_appended_to_patches_md_or_a_file_without_its_title_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            boa = boa_dir(tmp, HEAD % "" + "\n## Patch: appended here\n", {"x.md": "no title\n"})
            problems = " ".join(idx.check(boa))
            self.assertIn("## Patch", problems)
            self.assertIn("x.md", problems)


if __name__ == "__main__":
    unittest.main()
