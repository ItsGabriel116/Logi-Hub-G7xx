"""Testes da regra de versão: python -m unittest discover -s .github/scripts"""

import unittest

import version as v


class Bump(unittest.TestCase):
    def test_last_number_goes_up_to_nine(self):
        self.assertEqual(v.fmt(v.bump((1, 0, 0))), "1.0.1")
        self.assertEqual(v.fmt(v.bump((1, 3, 8))), "1.3.9")

    def test_rolls_over_instead_of_reaching_ten(self):
        self.assertEqual(v.fmt(v.bump((1, 3, 9))), "1.4.0")
        self.assertEqual(v.fmt(v.bump((1, 0, 9))), "1.1.0")

    def test_rolls_over_into_the_next_major(self):
        self.assertEqual(v.fmt(v.bump((1, 9, 9))), "2.0.0")
        self.assertEqual(v.fmt(v.bump((9, 9, 9))), "10.0.0")

    def test_never_produces_a_number_above_nine_in_minor_or_patch(self):
        cur = (1, 0, 0)
        for _ in range(2500):
            cur = v.bump(cur)
            self.assertLessEqual(cur[1], 9)
            self.assertLessEqual(cur[2], 9)
        self.assertEqual(cur, (26, 0, 0))  # 2500 passos = 25 * 100


class Apply(unittest.TestCase):
    def test_writes_the_version_into_cargo_toml_and_cargo_lock(self):
        import pathlib
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers = ["."]\n\n[workspace.package]\nversion = "0.1.0"\nedition = "2021"\n\n'
                '[package]\nname = "logihub"\nversion.workspace = true\n',
                encoding="utf-8",
            )
            (root / "Cargo.lock").write_text(
                'version = 4\n\n[[package]]\nname = "hidapi"\nversion = "2.6.7"\n\n'
                '[[package]]\nname = "logihub"\nversion = "0.1.0"\n\n'
                '[[package]]\nname = "logihub-desktop"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            old_root, v.ROOT = v.ROOT, root
            try:
                v.apply("1.4.0")
            finally:
                v.ROOT = old_root
            toml = (root / "Cargo.toml").read_text(encoding="utf-8")
            lock = (root / "Cargo.lock").read_text(encoding="utf-8")
            self.assertIn('[workspace.package]\nversion = "1.4.0"', toml)
            self.assertIn('name = "logihub"\nversion = "1.4.0"', lock)
            self.assertIn('name = "logihub-desktop"\nversion = "1.4.0"', lock)
            self.assertIn('name = "hidapi"\nversion = "2.6.7"', lock)  # outras dependências intactas


class Next(unittest.TestCase):
    def test_first_release_is_1_0_0(self):
        self.assertEqual(v.next_version([]), (1, 0, 0))
        self.assertEqual(v.next_version(["latest", "foo"]), (1, 0, 0))

    def test_uses_the_highest_semver_tag_not_the_alphabetical_one(self):
        self.assertEqual(v.fmt(v.next_version(["v1.0.2", "v1.0.9", "v1.0.10x", "v1.0.3"])), "1.1.0")
        self.assertEqual(v.fmt(v.next_version(["v1.2.0", "v1.9.0"])), "1.9.1")

    def test_old_zero_versions_still_start_at_1_0_0(self):
        self.assertEqual(v.next_version(["v0.1.0"]), (1, 0, 0))

    def test_rejects_garbage(self):
        with self.assertRaises(ValueError):
            v.parse("1.2")


if __name__ == "__main__":
    unittest.main()
