import tempfile
import unittest
from pathlib import Path

from bench import active, comparison, read, signature, stats


class Frames(unittest.TestCase):
    def test_measure_display_gaps_separately_from_host_time(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'drive.log'
            path.write_text(''.join(
                'SURFACE 100000 200000 300000\n'
                f'DRIVE {i} {i*32} {1 if i < 3 else 2} 35 {i*20000000} '
                '1000000 8000000 10000000 640 360 1 2 3 0\n'
                for i in range(21)))
            rows = read(path)
        self.assertEqual(len(active(rows)), 2)
        sample = stats(active(rows))
        self.assertEqual(sample['gap_50'], 20)
        self.assertEqual(sample['fps'], 50)
        self.assertEqual(sample['host_50'], 10)
        self.assertEqual(sample['acquire_50'], 0.1)
        self.assertEqual(sample['over_16.67'], 100)
        self.assertEqual(sample['over_33.33'], 0)
        reference = signature(rows)
        rows[1]['host'] += 10
        self.assertEqual(reference, signature(rows))
        rows[1]['pose'] = ('9', '2', '3', '0')
        self.assertNotEqual(reference, signature(rows))

    def test_same_weight_per_run(self):
        items = [dict(clock='fixed', track='track', run=i, version=version, gap_95=value)
                 for version, values in [('pre', [10, 30]), ('post', [15, 25])]
                 for i, value in enumerate(values)]
        row, = comparison(items)
        self.assertEqual(row['pre'], 20)
        self.assertEqual(row['change_pct'], 0)
        self.assertEqual(row['higher_pairs'], 1)
        with self.assertRaises(ValueError):
            list(comparison(items[:-1]))

    def test_missing_surface(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'drive.log'
            path.write_text('DRIVE 1 32 2 20 1000 100 200 300 640 360 1 2 3 0\n')
            with self.assertRaisesRegex(ValueError, 'without a surface'):
                read(path)
