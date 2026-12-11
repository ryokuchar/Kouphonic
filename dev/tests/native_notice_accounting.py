"""GPL-3.0-only. Regression controls for native license misclassification."""
from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'dev/scripts'))
from native_notice_accounting import digest, load_checked, verify_catalog


class NativeNoticeAccounting(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.accounting = load_checked(ROOT)
        cls.catalog = json.loads((ROOT / 'assets/licenses/catalog.json').read_text(encoding='utf-8'))

    def changed(self):
        catalog = deepcopy(self.catalog)
        return catalog, next(e for e in catalog['entries'] if e['name'] == 'FFmpeg')

    def check(self, catalog):
        return verify_catalog(catalog, self.accounting, ROOT)

    def test_current_native_selection_keeps_original_expression(self):
        entry = self.check(self.catalog)
        self.assertEqual(entry['expression'], 'LGPL-2.1-or-later')
        self.assertEqual(entry['selected_combined_expression'], 'GPL-3.0-only')

    def test_upstream_only_label_is_refused(self):
        catalog, entry = self.changed()
        entry['selected'] = ''
        with self.assertRaises(AssertionError):
            self.check(catalog)

    def test_rewriting_upstream_expression_is_refused(self):
        catalog, entry = self.changed()
        entry['expression'] = 'GPL-3.0-only'
        with self.assertRaises(AssertionError):
            self.check(catalog)

    def test_lgpl_combined_classification_is_refused(self):
        catalog, entry = self.changed()
        entry['selected_combined_expression'] = 'LGPL-2.1-or-later'
        with self.assertRaises(AssertionError):
            self.check(catalog)

    def test_dropped_project_notice_is_refused(self):
        catalog, entry = self.changed()
        missing = self.accounting['source_notices'][0]['sha256']
        entry['texts'] = [n for n in entry['texts'] if n['sha256'] != missing]
        with self.assertRaises(AssertionError):
            self.check(catalog)

    def test_dropped_upstream_lgpl_terms_are_refused(self):
        catalog, entry = self.changed()
        missing = digest((ROOT / 'native/build-inputs/source/COPYING.LGPLv2.1').read_bytes())
        entry['texts'] = [n for n in entry['texts'] if n['sha256'] != missing]
        with self.assertRaises(AssertionError):
            self.check(catalog)

    def test_dropped_project_gpl_terms_are_refused(self):
        catalog, entry = self.changed()
        missing = digest((ROOT / 'LICENSE').read_bytes())
        entry['texts'] = [n for n in entry['texts'] if n['sha256'] != missing]
        with self.assertRaises(AssertionError):
            self.check(catalog)

    def test_dropped_full_opus_copying_is_refused(self):
        catalog, _ = self.changed()
        entry = next(e for e in catalog['entries'] if e['name'] == 'Opus')
        missing = digest((ROOT / 'native/build-inputs/opus-source/COPYING').read_bytes())
        entry['texts'] = [n for n in entry['texts'] if n['sha256'] != missing]
        with self.assertRaises(AssertionError):
            self.check(catalog)


if __name__ == '__main__':
    unittest.main(verbosity=2)
