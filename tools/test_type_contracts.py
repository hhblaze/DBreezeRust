"""Verify that a saved inventory cannot hide stale type-level evidence."""
from pathlib import Path
import unittest
from unittest.mock import patch

import rust_public
import type_contracts


class RustDeclarations(unittest.TestCase):
    def test_inherent_specializations_are_distinct_and_deref_is_excluded(self):
        def block(typ):
            return (f'<section id="impl-Row"><h3 class="code-header">impl Row&lt;{typ}&gt;</h3></section>'
                    '<section id="method.copy_key"><h4 class="code-header">'
                    'pub fn <a href="#">copy_key</a>(&amp;self)</h4></section>')

        pages = {
            "all.html": '<a href="struct.Transaction.html"></a><a href="struct.Row.html"></a>',
            "struct.Transaction.html": '<section id="method.commit"><h4 class="code-header">'
                                       'pub fn commit(&amp;mut self)</h4></section>',
            "struct.Row.html": block("f32") + block("f64") + '<h2 id="deref-methods-str">' + block("str"),
        }
        with patch.object(Path, "read_text", lambda p, **kw: pages[p.name]):
            old = rust_public.inventory(Path("."))
            pages["struct.Row.html"] = block("f32")
            new = rust_public.inventory(Path("."))
            self.assertEqual(old - new, {("struct.Row.html", "method", "impl Row<f64> :: pub fn copy_key(&self)")})
            pages["struct.Transaction.html"] = ""
            with self.assertRaisesRegex(ValueError, "Transaction methods"):
                rust_public.inventory(Path("."))

    def test_binding_name_does_not_hide_parameter_type_or_order(self):
        sig = rust_public.signature
        old = sig("pub fn f(&amp;self, flag: bool, value: &amp;str)")
        self.assertEqual(old, sig("pub fn f(\n &amp;self, _flag: bool, value: &amp;str,\n)"))
        self.assertNotEqual(old, sig("pub fn f(&amp;self, _flag: u8, value: &amp;str)"))
        self.assertNotEqual(old, sig("pub fn f(&amp;self, value: &amp;str, _flag: bool)"))
        self.assertNotEqual(sig("pub fn f() -> (u8,)"), sig("pub fn f() -> (u8)"))


class SavedTypes(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(__file__).resolve().parents[1]
        cls.types = root / "tools/api-types.tsv"
        cls.rows = (root / "_docs/api-map.tsv").read_text(encoding="utf-8").splitlines()
        cls.columns = cls.rows[0].split("\t")

    def check_change(self, kind, column, replacement):
        rows = self.rows.copy()
        for index, row in enumerate(rows):
            fields = row.split("\t")
            if fields[2:4] != [kind, "DBreeze.Transactions.TransactionsJournal"]:
                continue
            i = self.columns.index(column)
            self.assertNotEqual(fields[i], replacement)
            fields[i] = replacement
            rows[index] = "\t".join(fields)
            break
        else:
            self.fail(f"Missing journal {kind}")
        with self.assertRaisesRegex(SystemExit, "Stale API type metadata.*TransactionsJournal"):
            type_contracts.check_saved(rows, self.types)

    def test_inventory(self):
        type_contracts.check_saved(self.rows, self.types)

    def test_member_changes_invalidate_the_type_hash(self):
        self.check_change("Constructor", "journal_sha256", "0" * 64)
        self.check_change("Method", "rust", "different_member")

    def test_type_metadata_must_match_declared_members(self):
        self.check_change("Type", "covered_members", "0")
        self.check_change("Type", "declared_members", "0")
        self.check_change("Type", "members_sha256", "-")


if __name__ == "__main__":
    unittest.main()
