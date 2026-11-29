"""The harmonic analyser: key areas, function and chord-scale for a chart that has none.

The rules analyser and its tests replace these; until then only the key names are checked.
"""
import json
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "src"))
from jazzlab import analyse as A  # noqa: E402



class KeyNames(unittest.TestCase):
    def test_key_names(self):
        self.assertEqual(A.normalise_key("Eb"), "Eb")
        self.assertIsNone(A.normalise_key("nonsense"))
        self.assertIsNone(A.normalise_key(""))


if __name__ == "__main__":
    unittest.main()
