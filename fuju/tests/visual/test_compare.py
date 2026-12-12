import tempfile
import unittest
from pathlib import Path

from PIL import Image

from compare import compare


class PixelComparison(unittest.TestCase):
    def test_single_channel_change_is_counted_at_one_location(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            original, candidate = root / "original.png", root / "candidate.png"
            image = Image.new("RGB", (2, 2), "black")
            image.save(original)
            image.save(candidate)
            self.assertEqual(compare(original, candidate)["different_pixels"], 0)

            image.putpixel((1, 0), (255, 0, 0))
            image.save(candidate)
            result = compare(original, candidate, root / "delta.png")
            self.assertEqual(result["different_pixels"], 1)
            self.assertEqual(result["different_percent"], 25.0)
            self.assertEqual(result["mean_absolute_channel_error"], 21.25)

    def test_geometry_mismatch_is_rejected(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            left, right = root / "left.png", root / "right.png"
            Image.new("RGB", (3, 2)).save(left)
            Image.new("RGB", (2, 3)).save(right)
            with self.assertRaises(ValueError):
                compare(left, right)


if __name__ == "__main__":
    unittest.main()
