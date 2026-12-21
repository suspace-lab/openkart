import tempfile
import unittest
from pathlib import Path

from replay import detailed
from summary import describe


class Probe(unittest.TestCase):
    def test_align_wall_cpu_and_cumulative_counters(self):
        block = """PARTS 300 200 4000000 3500000 12000 10000
UPDATE 12000000 6000000
SURFACE 1000000 13000000 200000
STEAL {steal} 2
SCHED 8000000 34000000 {throttle} 100000 {wait} 3
DRIVE {tick} {sim} 2 122 {end} 4100000 16000000 20200000 640 360 1 2 3 0
"""
        with tempfile.TemporaryDirectory() as directory:
            p = Path(directory) / 'a.log'
            p.write_text(block.format(tick=1, sim=32, end=30000000, steal=10, throttle=1, wait=100)
                         + block.format(tick=2, sim=62, end=52000000, steal=12, throttle=1, wait=450))
            row = detailed(p)[1]
            self.assertEqual(row['sim_delta'], 30)
            self.assertEqual(row['gap'], 22)
            self.assertEqual(row['queue_ns_delta'], 350)
            self.assertEqual(row['throttles_delta'], 0)
            self.assertEqual(row['steal_ticks_delta'], 2)
            self.assertEqual(row['update_cpu'], 6)
            self.assertEqual(row['advance_cpu'], 3.5)
            self.assertAlmostEqual(row['sim_cpu'], 3.5102)
            self.assertEqual(row['draw_process'], 34)
            full = describe([row])
            self.assertEqual(full['steal_frames'], 1)
            self.assertEqual(full['over50'], 0)
            self.assertEqual(full['excess_over100_ms'], 0)
            spikes = describe([
                dict(row, trace=0, gap='100', draw_cpu='80'),
                dict(row, trace=0, gap='125', draw_cpu='48', sim_cpu='3'),
                dict(row, trace=0, gap='140', draw_cpu='65', update_cpu='60'),
                dict(row, trace=0, gap='110', draw_cpu='7', update='101'),
            ])
            self.assertEqual(spikes['over100'], 3)
            self.assertEqual(spikes['gap_p99'], 140)
            self.assertIsNone(spikes['prepare_cpu_p99'])
            old = p.read_text()
            measured = old.replace('UPDATE ', 'ACQUIRE_CPU 13000000\nUPDATE ').replace(
                'SCHED ', 'DRAW_START_CPU 10000000\nSCHED ')
            p.write_text(measured)
            timed = detailed(p)[1]
            self.assertEqual(timed['prepare_cpu'], 3)
            self.assertEqual(describe([timed])['prepare_cpu_p99'], 3)
            for bad in [measured.replace('13000000', '9999999'),
                        measured.replace('DRAW_START_CPU 10000000\n', '', 1)]:
                p.write_text(bad)
                with self.assertRaisesRegex(ValueError, 'preparation'):
                    detailed(p)
            p.write_text(old)
            self.assertEqual(spikes['gap_max'], 140)
            self.assertEqual(spikes['excess_over100_ms'], 75)
            self.assertEqual(spikes['draw_cpu_over50_in_over100'], 1)
            self.assertEqual(spikes['main_cpu_over50_in_over100'], 2)
            lean = [line for line in p.read_text().splitlines() if not line.startswith('STEAL ')]
            p.write_text('\n'.join(' '.join(line.split()[:3]) if line.startswith('SCHED ')
                                   else line for line in lean))
            light_row = detailed(p)[1]
            self.assertNotIn('steal_frames', describe([light_row]))
            self.assertEqual(light_row['advance_cpu'], row['advance_cpu'])
            p.write_text(p.read_text().replace('PARTS ', 'MISSING '))
            with self.assertRaisesRegex(ValueError, 'missing probe'):
                detailed(p)
