"""Run two instrumented desktop binaries, or summarize saved logs."""
import argparse
import csv
import math
import os
from pathlib import Path
import statistics
import subprocess
import tempfile

TRACKS = ('abyss_I01', 'village_R01')
METRICS = ('gap', 'host', 'simulation', 'draw', 'acquire', 'render', 'present', 'other_draw')


def read(path):
    rows, surface, previous = [], None, None
    for line in path.read_text(errors='replace').splitlines():
        if line.startswith('SURFACE '):
            surface = [int(v) / 1e6 for v in line.split()[1:]]
        if not line.startswith('DRIVE '):
            continue
        if surface is None:
            raise ValueError(f'{path}: frame without a surface')
        _, tick, sim, phase, speed, end, step, draw, host, w, h, *pose = line.split()
        if len(pose) != 4:
            raise ValueError(f'{path}: missing pose')
        gap = (int(end) - previous) / 1e6 if previous is not None else None
        previous = int(end)
        rows.append(dict(tick=int(tick), sim=float(sim), phase=int(phase),
                         speed=float(speed), size=f'{w}x{h}', pose=tuple(pose),
                         gap=gap, simulation=int(step)/1e6, draw=int(draw)/1e6,
                         host=int(host)/1e6, **dict(zip(METRICS[4:7], surface, strict=True))))
        rows[-1]['other_draw'] = rows[-1]['draw'] - sum(surface)
        if rows[-1]['other_draw'] < 0:
            raise ValueError(f'{path}: inconsistent draw timings')
        surface = None
    if not rows:
        raise ValueError(f'{path}: no desktop frames')
    return rows


def active(rows):
    # Discard transition frames and the first 16 racing frames.
    return [r for r in rows if r['phase'] == 2 and r['gap'] is not None][16:]


def signature(rows):
    return [(r['tick'], r['sim'], r['phase'], r['speed'], r['size'], r['pose']) for r in rows]


def stats(rows):
    result = {'frames': len(rows), 'max_kmh': max(r['speed'] for r in rows)}
    for key in METRICS:
        values = sorted(r[key] for r in rows)
        for p in (50, 95, 99):
            result[f'{key}_{p}'] = values[math.ceil(len(rows)*p/100)-1]
    gaps = [r['gap'] for r in rows]
    result.update(fps=1000 / statistics.mean(gaps), worst=max(gaps))
    for threshold in (16.67, 33.33, 50, 100):
        result[f'over_{threshold}'] = 100 * sum(g > threshold for g in gaps) / len(gaps)
    return result


def launch(binary, output, track, clock, frames, size):
    with tempfile.TemporaryDirectory() as tmp, output.open('x') as log:
        env = dict(os.environ, BENCH_CLOCK=clock, BENCH_FRAMES=str(frames),
                   OPENKART_CONFIG=str(Path(tmp)/'empty.yaml'),
                   OPENKART_GHOST_DIR=str(Path(tmp)/'records'))
        command = [binary.resolve(), 'run', '--client', os.environ['OPENKART_TEST_P3563_DATA'],
                   '--region', 'cn', '--track', track, '--kart', 'dragonSaberX',
                   '--character', 'bazzi', '--laps', '1', '--ghost', 'off', '--records', 'off',
                   '--no-profile', '--no-loadout-defaults', '--windowed',
                   '--width', str(size[0]), '--height', str(size[1]), '--bypass-param-confirm']
        subprocess.run(command, check=True, stdout=log, stderr=subprocess.STDOUT,
                       timeout=600, env=env)


def comparison(summaries):
    """Compare run medians. Do not pool frames from runs of different lengths."""
    groups = {}
    for item in summaries:
        key = (item['clock'], item['track'])
        groups.setdefault(key, {'pre': [], 'post': []})[item['version']].append(item)
    for (clock, track), pair in groups.items():
        if not pair['pre'] or [r['run'] for r in pair['pre']] != [r['run'] for r in pair['post']]:
            raise ValueError('unpaired runs')
        for metric in pair['pre'][0]:
            if metric in ('clock', 'track', 'run', 'version'):
                continue
            old, new = ([r[metric] for r in pair[k]] for k in ('pre', 'post'))
            a, b = statistics.median(old), statistics.median(new)
            yield dict(clock=clock, track=track, metric=metric,
                       pre=a, post=b, difference=b-a,
                       change_pct=100*(b/a-1) if a else None,
                       pre_min=min(old), pre_max=max(old),
                       post_min=min(new), post_max=max(new),
                       higher_pairs=sum(y > x for x, y in zip(old, new)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path)
    parser.add_argument('--binaries', nargs=2, type=Path, metavar=('OLD', 'NEW'))
    parser.add_argument('--size', nargs=2, type=int, default=(640, 360))
    parser.add_argument('--rounds', type=int, default=4)
    parser.add_argument('--frames', type=int, default=150)
    parser.add_argument('--wall-frames', type=int, default=180)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--dynamic-fixed-only', action='store_true',
                        help='only run the matching dynamic drive, e.g. for longer samples')
    mode.add_argument('--dynamic-wall-only', action='store_true',
                      help='only run the dynamic drive with desktop timing')
    args = parser.parse_args()
    if args.rounds < 1 or min(args.frames, args.wall_frames) < 48:
        parser.error('use at least one round and 48 racing ticks')
    directory = args.directory
    if args.binaries:
        directory.mkdir(parents=True, exist_ok=False)
    binaries = dict(zip(('pre', 'post'), args.binaries or (None, None)))
    summaries, samples = [], []
    refs = {}
    cases = [('fixed', TRACKS[0])]
    if args.dynamic_wall_only:
        cases = [('wall', TRACKS[0])]
    elif not args.dynamic_fixed_only:
        cases.extend([('fixed', TRACKS[1]), ('wall', TRACKS[0])])
    for i in range(args.rounds):
        for clock, track in cases:
            frames = args.frames if clock == 'fixed' else args.wall_frames
            for ver in (('pre', 'post') if i % 2 == 0 else ('post', 'pre')):
                path = directory / f'{i}-{clock}-{track}-{ver}.log'
                if args.binaries:
                    launch(binaries[ver], path, track, clock, frames, args.size)
                rows = read(path)
                selected = active(rows)
                if rows[-1]['phase'] != 2 or len(selected) < frames - 15 or max(
                        r['speed'] for r in selected) < 10:
                    raise ValueError(f'{path}: incomplete drive')
                if clock == 'fixed':
                    sig = signature(rows)
                    if sig != refs.setdefault(track, sig):
                        raise ValueError(f'{path}: fixed drive diverged')
                if {r['size'] for r in rows} != {'%dx%d' % tuple(args.size)}:
                    raise ValueError(f'{path}: unexpected physical size')
                item = dict(run=i, clock=clock, track=track, version=ver, **stats(selected))
                samples.extend(dict(run=i, clock=clock, track=track, version=ver,
                                    **row) for row in selected)
                summaries.append(item)
                print(path.name, len(selected), round(item['fps'], 2), flush=True)
    tables = [('summary', summaries), ('frames', samples), ('comparison', list(comparison(summaries)))]
    for name, records in tables:
        with (directory / f'{name}.csv').open('w', newline='') as out:
            writer = csv.DictWriter(out, fieldnames=list(records[0]))
            writer.writeheader()
            writer.writerows(records)


if __name__ == '__main__':
    main()
