"""Instrument a disposable git archive. Never modify a checkout or shipping build."""
from pathlib import Path
import sys


def replace(src, anchor, patch):
    if src.count(anchor) != 1:
        raise ValueError(f"expected one occurrence of {anchor!r}")
    return src.replace(anchor, patch)


def instrument(root):
    if (root / '.git').exists():
        raise ValueError("use a disposable git archive")
    crates = root / 'crates'
    old = not (crates / 'race-host').exists()
    host = crates / ('runtime' if old else 'race-host') / 'src/desktop.rs'
    engine = crates / ('renderer' if old else 'race-engine') / 'src/renderer_frame.rs'
    r = engine.read_text()
    r = replace(r, 'let output = if offscreen.is_some() {', '''
        let surface_start = std::time::Instant::now();
        let output = if offscreen.is_some() {''')
    r = replace(r, '            output.present();', '''            let before_present = std::time::Instant::now();
            output.present();
            let after_present = std::time::Instant::now();
            if let Some(a) = acquired {
                eprintln!("SURFACE {} {} {}", (a - surface_start).as_nanos(),
                    (before_present - a).as_nanos(), (after_present - before_present).as_nanos());
            }''')
    s = host.read_text()
    s = replace(s, 'let elapsed_ms = self.pacing.advance(Instant::now());', '''
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        static MODE: std::sync::OnceLock<(bool, u32)> = std::sync::OnceLock::new();
        let (fixed, limit) = *MODE.get_or_init(|| (
            std::env::var("BENCH_CLOCK").unwrap() == "fixed",
            std::env::var("BENCH_FRAMES").unwrap().parse().unwrap()));
        let begin = Instant::now();
        let epoch = *START.get_or_init(|| begin);
        let real_ms = self.pacing.advance(begin);
        let t = self.clock.sim_ms();
        static RACING: std::sync::OnceLock<(f64, u32)> = std::sync::OnceLock::new();
        let racing = session.last.phase == 2;
        let elapsed_ms = if !racing { 100. } else if fixed { 32. } else { real_ms };
        if advance_clock {
            self.input.logical("forward", true, t);
            if racing {
                let (start, _) = *RACING.get_or_init(|| (t, self.ticks));
                let age = t - start;
                self.input.logical("left", (1000.0..1128.0).contains(&age), t);
                self.input.logical("right", (1352.0..1480.0).contains(&age), t);
            }
        }''')
    s = replace(s, 'let finished_obs = session.last.clone();', '''
        let simulated = Instant::now();
        let finished_obs = session.last.clone();''')
    s = replace(s, 'let draw_res = match &mut self.preview {', '''
        let drawing = Instant::now();
        let draw_res = match &mut self.preview {''')
    s = replace(s, 'let finish = match draw_res {', '''
        let drawn = Instant::now();
        let finish = match draw_res {''')
    s = replace(s, 'let continuous = advance_clock', '''
        let done = Instant::now();
        if advance_clock {
            if acquired.is_none() { return Err("benchmark missed presentation".into()); }
            eprintln!("DRIVE {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                self.ticks, self.clock.sim_ms(), obs.phase, obs.speed_kmh,
                (done - epoch).as_nanos(), (simulated - begin).as_nanos(),
                (drawn - drawing).as_nanos(), (done - begin).as_nanos(),
                self.physical_size[0], self.physical_size[1],
                obs.position[0].to_bits(), obs.position[1].to_bits(),
                obs.position[2].to_bits(), obs.section);
            if RACING.get().is_some_and(|&(_, first)| self.ticks >= first + limit) {
                return Ok(Some(Outcome::Quit));
            }
        }
        let continuous = advance_clock''')
    host.write_text(s)
    engine.write_text(r)


if __name__ == '__main__':
    instrument(Path(sys.argv[1]))
