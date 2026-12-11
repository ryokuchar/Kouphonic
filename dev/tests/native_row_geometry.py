"""GPL-3.0-only. Fake original-window API; no desktop/process/media queries."""
import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("row_geometry_metadata", ROOT / "dev/scripts/native_validation/win32_metadata.py")
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class Fake:
    def GetClientRect(self, hwnd, out):
        assert hwnd == 44
        out._obj.left, out._obj.top, out._obj.right, out._obj.bottom = 0, 0, 1234, 830
        return 1
    def ClientToScreen(self, hwnd, out):
        assert hwnd == 44
        out._obj.x, out._obj.y = 663, 283
        return 1
    def GetDpiForWindow(self, hwnd):
        assert hwnd == 44
        return 120

class Geometry(unittest.TestCase):
    def test_original_client_is_independent_of_outer_rect(self):
        reader = object.__new__(module.Win32Metadata)
        reader.u = Fake()
        self.assertEqual(reader.client_geometry(44), dict(client_width_physical=1234,
            client_height_physical=830, client_origin_screen_physical=dict(x=663, y=283), dpi=120, dpi_available=True))
    def test_missing_dpi_is_unavailable_not_inferred_125(self):
        reader = object.__new__(module.Win32Metadata)
        reader.u = Fake()
        reader.u.GetDpiForWindow = lambda hwnd: 0
        result = reader.client_geometry(44)
        self.assertIsNone(result["dpi"])
        self.assertFalse(result["dpi_available"])

if __name__ == "__main__":
    unittest.main()
