"""Replay recorded simulation times on two Linux desktop builds with extra probes."""
import argparse
import csv
import os
from pathlib import Path

from bench import active, launch, read, signature


def detailed(path):
    rows = read(path)
    extras = []
    block = {}
    previous = None
    for line in path.read_text(errors='replace').splitlines():
        words = line.split()
        if not words:
            continue
        if words[0] in ('PARTS', 'UPDATE', 'STEAL', 'SCHED', 'DRAW_START_CPU', 'ACQUIRE_CPU'):
            block[words[0]] = words[1:]
        if words[0] != 'DRIVE':
            continue
        row = rows[len(extras)]
        if not {'PARTS', 'UPDATE', 'SCHED'} <= set(block):
            raise ValueError(f'{path}: missing probe at tick {row["tick"]}')
        scene, scpu, advance, acpu, delivery, dcpu = map(int, block['PARTS'])
        update, ucpu = map(int, block['UPDATE'])
        draw_cpu, process, *schedule = block['SCHED']
        # Both timestamps are absolute main-thread CPU clocks. Never infer
        # preparation by subtracting app.update from the entire draw call.
        if 'DRAW_START_CPU' in block or 'ACQUIRE_CPU' in block:
            if not {'DRAW_START_CPU', 'ACQUIRE_CPU'} <= block.keys():
                raise ValueError(f'{path}: incomplete preparation probes')
            prepare = int(block['ACQUIRE_CPU'][0]) - int(block['DRAW_START_CPU'][0])
            if not 0 <= prepare <= int(draw_cpu):
                raise ValueError(f'{path}: preparation outside draw interval')
            row['prepare_cpu'] = prepare / 1e6
        core = None
        counters = dict(sim=row['sim'])
        if schedule:
            steal, core = map(int, block['STEAL'])
            throttles, runtime, queue, slices = schedule
            counters.update(steal_ticks=steal, run_ns=int(runtime), queue_ns=int(queue),
                            slices=int(slices))
            if throttles != 'NA':
                counters['throttles'] = int(throttles)
        if previous is not None:
            row.update({k + '_delta': v - previous[k] for k, v in counters.items()})
        previous = counters
        row.update(core=core, scene=scene/1e6, scene_cpu=scpu/1e6,
                   advance=advance/1e6, advance_cpu=acpu/1e6,
                   delivery=delivery/1e6, delivery_cpu=dcpu/1e6,
                   sim_cpu=(scpu+acpu+dcpu)/1e6, update=update/1e6, update_cpu=ucpu/1e6,
                   draw_cpu=int(draw_cpu)/1e6, draw_process=int(process)/1e6)
        extras.append(row)
        block.clear()
    if any('prepare_cpu' in r for r in extras) and not all('prepare_cpu' in r for r in extras):
        raise ValueError(f'{path}: inconsistent preparation probes')
    return extras


def run(args):
    if args.binaries:
        args.out.mkdir(parents=True)
    samples = []
    for index, source in enumerate(args.logs):
        original = read(source)
        first = next(i for i, r in enumerate(original) if r['phase'] == 2)
        if not first or original[-1]['phase'] != 2 or len(active(original)) < 32:
            raise ValueError(f'{source}: expected a desktop driving log')
        if any(r['tick'] != i for i, r in enumerate(original, 1)):
            raise ValueError(f'{source}: missing or repeated tick')
        n = original[-1]['tick'] - original[first]['tick']
        size = tuple(map(int, original[0]['size'].split('x')))
        times = args.out / f'{index}.times'
        if args.binaries:
            times.write_text(''.join(f'{r["sim"]}\n' for r in original))
        versions = ['pre', 'post', 'recompute'] if args.control else ['pre', 'post']
        if index % 2:
            versions.reverse()
        for version in versions:
            log = args.out / f'{index}-{version}.log'
            if args.binaries:
                os.environ['DRIVE_TIMES'] = str(times.resolve())
                os.environ.pop('DRIVE_RECOMPUTE', None)
                if version == 'recompute':
                    os.environ['DRIVE_RECOMPUTE'] = '1'
                launch(args.binaries[int(version != 'pre')], log, 'abyss_I01', 'wall', n, size)
            rows = detailed(log)
            if signature(rows) != signature(original):
                raise ValueError(f'{log}: replay diverged from {source}')
            selected = active(rows)
            samples.extend(dict(trace=index, source=source.name, version=version, **r)
                           for r in selected)
            print(log.name, len(selected), 'matched', flush=True)
    with (args.out/'diagnostics.csv').open('w', newline='') as dest:
        fields = list(samples[0])
        if 'prepare_cpu' not in fields and any('prepare_cpu' in r for r in samples):
            fields.append('prepare_cpu')
        writer = csv.DictWriter(dest, fieldnames=fields)
        writer.writeheader()
        writer.writerows(samples)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('logs', type=Path, nargs='+', help='abyss_I01 live logs from bench.py')
    parser.add_argument('--binaries', type=Path, nargs=2)
    parser.add_argument('--control', action='store_true', help='force scene recomputation on new build')
    run(parser.parse_args())
