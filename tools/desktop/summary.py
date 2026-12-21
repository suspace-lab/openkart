"""Summarize paired diagnostics. Units are ms unless the column is a count."""
import csv
import math
from pathlib import Path
from statistics import median
import sys


def describe(rows):
    slow = [r for r in rows if float(r['gap']) > 50]
    severe = [r for r in slow if float(r['gap']) > 100]
    data = {'frames': len(rows), 'over50': len(slow),
            'over100': len(severe),
            'draw_majority_over50': sum(float(r['draw']) > float(r['gap'])/2 for r in slow)}
    for k in ('gap', 'simulation', 'scene', 'advance', 'advance_cpu', 'delivery',
              'draw', 'draw_cpu', 'update', 'update_cpu', 'present'):
        col = sorted(float(r[k]) for r in rows)
        data[k + '_p50'] = median(col)
        data[k + '_p95'] = col[math.ceil(.95*len(col))-1]
        data[k + '_p99'] = col[math.ceil(.99*len(col))-1]
    # Leave old recordings blank, including partial groups.
    prep = sorted(float(r['prepare_cpu']) for r in rows if r.get('prepare_cpu') not in (None, ''))
    complete = len(prep) == len(rows)
    data['prepare_cpu_p50'] = median(prep) if complete else None
    data['prepare_cpu_p99'] = prep[math.ceil(.99*len(prep))-1] if complete else None
    data['prepare_cpu_over50_in_over100'] = (
        sum(float(r['prepare_cpu']) > 50 for r in severe) if complete else None)
    data['outside_p50'] = median(float(r['gap']) - float(r['host']) for r in rows)
    # Count a long interval once even if several nested probes spike together.
    # CPU clocks describe thread time, including work inside graphics drivers.
    data['gap_max'] = max(float(r['gap']) for r in rows)
    data['excess_over100_ms'] = sum(float(r['gap']) - 100 for r in severe)
    data['draw_cpu_over50_in_over100'] = sum(float(r['draw_cpu']) > 50 for r in severe)
    data['main_cpu_over50_in_over100'] = sum(
        float(r['sim_cpu']) + float(r['draw_cpu']) > 50 for r in severe)
    if 'steal_ticks_delta' in rows[0]:
        data['steal_frames'] = sum(int(r['steal_ticks_delta']) > 0 for r in rows)
        data['steal_over50'] = sum(int(r['steal_ticks_delta']) > 0 for r in slow)
        data['prior_steal_over50'] = sum(
            a['trace'] == b['trace'] and int(a['steal_ticks_delta']) > 0
            and float(b['gap']) > 50 for a, b in zip(rows, rows[1:]))
    return data


def summarize(directory):
    groups = {}
    with (directory / 'diagnostics.csv').open() as stream:
        for row in csv.DictReader(stream):
            for trace in (row['trace'], 'all'):
                groups.setdefault((trace, row['version']), []).append(row)
    with (directory / 'summary.csv').open('w', newline='') as stream:
        writer = None
        for (trace, version), rows in sorted(groups.items()):
            result = dict(trace=trace, version=version, **describe(rows))
            if writer is None:
                writer = csv.DictWriter(stream, fieldnames=list(result))
                writer.writeheader()
            writer.writerow(result)


if __name__ == '__main__':
    summarize(Path(sys.argv[1]))
