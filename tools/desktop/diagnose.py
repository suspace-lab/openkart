"""Extra Linux x86_64 timing probes, only for disposable desktop archives."""
import sys
from pathlib import Path
from instrument import instrument, replace

CLOCK = '''
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn probe_cpu(clock: i32) -> u64 {
    unsafe extern "C" {
        fn clock_gettime(clock: i32, out: *mut [i64; 2]) -> i32;
    }
    let mut ts = [0_i64; 2];
    // SAFETY: Linux x86_64 timespec has two consecutive signed 64-bit fields.
    assert_eq!(unsafe { clock_gettime(clock, &mut ts) }, 0);
    (ts[0] * 1_000_000_000 + ts[1]) as u64
}
'''


def diagnose(root):
    instrument(root)
    crates = root / 'crates'
    old = not (crates / 'race-host').exists()
    host = crates / ('runtime' if old else 'race-host') / 'src'
    engine = crates / ('renderer' if old else 'race-engine') / 'src/renderer_frame.rs'
    session = host / 'host/session.rs'
    desktop = host / 'desktop.rs'
    s = replace(session.read_text(), 'self.update_track_scene(now_ms, self.last.position)?;', '''
        let w0 = std::time::Instant::now();
        let c0 = probe_cpu(3);
        self.update_track_scene(now_ms, self.last.position)?;
        let c1 = probe_cpu(3);
        let w1 = std::time::Instant::now();''')
    anchor = '        let mut obs = ' + ('decode_race_reply_with_feedback' if old else 'self.decoded(decode_race_reply_with_feedback')
    s = replace(s, anchor, '''        let w2 = std::time::Instant::now();
        let c2 = probe_cpu(3);
''' + anchor)
    pos = s.index('        Ok(&self.last)', s.index(anchor))
    s = s[:pos] + '''        let c3 = probe_cpu(3);
        eprintln!("PARTS {} {} {} {} {} {}", (w1-w0).as_nanos(), c1-c0,
            (w2-w1).as_nanos(), c2-c1, w2.elapsed().as_nanos(), c3-c2);
''' + s[pos:]
    session.write_text(s + CLOCK)
    s = replace(desktop.read_text(), 'let begin = Instant::now();', '''
        static TIMES: std::sync::OnceLock<Option<Vec<f64>>> = std::sync::OnceLock::new();
        let times = TIMES.get_or_init(|| std::env::var("DRIVE_TIMES").ok().map(|p|
            std::fs::read_to_string(p).unwrap().lines().map(|v| v.parse().unwrap()).collect()));
        let begin = Instant::now();''')
    s = replace(s, 'if !racing { 100. }', '''if let Some(times) = times {
            if advance_clock { times[self.ticks as usize] - t } else { 0. }
        } else if !racing { 100. }''')
    s = replace(s, 'let drawing = Instant::now();', '''let cpu_start = probe_cpu(3);
        let process_start = probe_cpu(2);
        let drawing = Instant::now();''')
    s = replace(s, 'let drawn = Instant::now();', '''let drawn = Instant::now();
        let cpu_draw = probe_cpu(3) - cpu_start;
        let process_draw = probe_cpu(2) - process_start;''')
    s = replace(s, 'if acquired.is_none()', '''static DELAY: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
            eprintln!("DRAW_START_CPU {cpu_start}");
            if let Some(delay) = *DELAY.get_or_init(|| std::env::var("DRIVE_DELAY_US").ok().map(|x| x.parse().unwrap())) {
                if delay != 0 { std::thread::sleep(std::time::Duration::from_micros(delay)); }
                eprintln!("SCHED {cpu_draw} {process_draw}");
            } else {
                let cpu_stat = std::fs::read_to_string("/proc/stat").unwrap();
                let steal = cpu_stat.split_whitespace().nth(8).unwrap();
                let task_stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
                let on_cpu = task_stat.rsplit_once(')').unwrap().1.split_whitespace().nth(36).unwrap();
                eprintln!("STEAL {steal} {on_cpu}");
                let sched = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
                let throttled = std::fs::read_to_string("/sys/fs/cgroup/cpu.stat").unwrap_or_default();
                let count = throttled.lines().find_map(|l| l.strip_prefix("nr_throttled ")).unwrap_or("NA");
                eprintln!("SCHED {cpu_draw} {process_draw} {count} {}", sched.trim());
            }
            if acquired.is_none()''')
    desktop.write_text(s + CLOCK)
    s = replace(engine.read_text(), '        app.update();\n        let preparation_failure', '''
        let u0 = std::time::Instant::now();
        let cpu0 = probe_cpu(3);
        app.update();
        let app_cpu = probe_cpu(3) - cpu0;
        let app_ns = u0.elapsed().as_nanos();
        let preparation_failure''')
    s = replace(s, 'let surface_start = std::time::Instant::now();', """
        let acquire_cpu = probe_cpu(3);
        let surface_start = std::time::Instant::now();""")
    s = replace(s, 'eprintln!("SURFACE', 'eprintln!("ACQUIRE_CPU {acquire_cpu}\\nUPDATE {app_ns} {app_cpu}");\n                eprintln!("SURFACE')
    engine.write_text(s + CLOCK)
    if not old:
        scene = crates / 'simulation/src/scene/mod.rs'
        s = replace(scene.read_text(), '        self.cached.fill(false);\n        self.reached.fill(false);', '''
        static RECOMPUTE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *RECOMPUTE.get_or_init(|| std::env::var_os("DRIVE_RECOMPUTE").is_some()) {
            self.fixed_chain.fill(false);
        }
        self.cached.fill(false);
        self.reached.fill(false);''')
        scene.write_text(s)


if __name__ == '__main__':
    diagnose(Path(sys.argv[1]))
