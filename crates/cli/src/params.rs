//! Resolve explicit command-line keywords before opening the desktop window.
use super::{
    config::RunRequest, search::keyword_matches, AssetEntry, AssetKind, Catalog, EquipmentSlot,
    RacePack, RunArgs,
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::{self, BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
};

fn can_prompt(args: &RunArgs, ci: bool, terminal: bool) -> bool {
    terminal && !ci && !args.headless && args.screenshot.is_none()
}

pub(super) fn prepare(
    config: &Path,
    client: &Path,
    request: &mut RunRequest,
    args: &mut RunArgs,
) -> Result<Option<(RacePack, Catalog)>, String> {
    if args.track.is_none()
        && args.kart.is_none()
        && args.character.is_none()
        && [&args.skid_mark, &args.exhaust, &args.tail_light, &args.wrap]
            .iter()
            .all(|v| v.as_deref().is_none_or(|q| q.trim().parse::<u16>().is_ok()))
    {
        return Ok(None);
    }
    let (mut pack, catalog) = RacePack::discover(client, request.region, &mut |_| {})
        .map_err(|err| format!("cannot read local pack {}: {err}", client.display()))?;
    let interactive = can_prompt(
        args,
        std::env::var_os("CI").is_some(),
        io::stdin().is_terminal() && io::stdout().is_terminal() && io::stderr().is_terminal(),
    );
    let mut path = config.as_os_str().to_owned();
    path.push(".params.json");
    let mut session = Session {
        input: io::stdin().lock(),
        interactive,
        path: path.into(),
        scope: format!(
            "{:?} {:?}",
            client.canonicalize().as_deref().unwrap_or(client),
            request.region
        ),
        pending: BTreeMap::new(),
        resolved: Mapping::new(),
    };
    for (kind, flag, raw, target) in [
        (AssetKind::Track, "track", &args.track, &mut request.track),
        (AssetKind::Kart, "kart", &args.kart, &mut request.kart),
        (
            AssetKind::Character,
            "character",
            &args.character,
            &mut request.character,
        ),
    ] {
        let Some(raw) = raw else { continue };
        let (query, suffix) = if kind == AssetKind::Track {
            raw.trim()
                .split_once(':')
                .map_or((raw.as_str(), None), |(q, v)| (q, Some(v)))
        } else {
            (raw.as_str(), None)
        };
        let entries = catalog.entries(kind);
        // Keep pack-specific exact aliases and track model validation in the runtime.
        let exact = catalog.resolve(kind, query);
        if let Some(id) = session.resolve(flag, query, entries, exact.as_deref().ok())? {
            let selector = suffix.map_or_else(|| id.clone(), |v| format!("{id}:{v}"));
            let resolved = catalog.resolve(kind, &selector)?;
            if suffix.is_some() {
                session
                    .resolved
                    .insert(format!("--{flag}"), resolved.clone());
            }
            *target = Some(resolved);
        } else {
            catalog.resolve(kind, raw)?;
        }
    }
    for (slot, flag, target) in [
        (EquipmentSlot::SkidMark, "skid-mark", &mut args.skid_mark),
        (EquipmentSlot::Exhaust, "exhaust", &mut args.exhaust),
        (EquipmentSlot::TailLight, "tail-light", &mut args.tail_light),
        (EquipmentSlot::Wrap, "wrap", &mut args.wrap),
    ] {
        let Some(query) = target.as_deref() else {
            continue;
        };
        if query.trim().parse::<u16>().is_ok() {
            continue;
        }
        let equipment = pack.equipment_catalog()?;
        let items = equipment.items(slot)?;
        let normalized = query.trim().to_lowercase();
        let entries: Vec<_> = items
            .into_iter()
            .map(|item| {
                // Internal names remain valid even when list shows a localized title.
                let id = item.key(slot);
                let name = if item
                    .internal
                    .as_ref()
                    .is_some_and(|n| n.to_lowercase() == normalized)
                {
                    item.internal
                } else {
                    item.title.or(item.internal)
                };
                AssetEntry { id, name }
            })
            .collect();
        if let Some(id) = session.resolve(flag, query, &entries, None)? {
            *target = Some(id);
        } else if !entries
            .iter()
            .any(|e| e.id.eq_ignore_ascii_case(query.trim()))
        {
            return Err(format!("no --{flag} item matched {query:?}"));
        }
    }
    session.finish_and_print(args.bypass_param_confirm, std::env::args_os(), io::stderr())?;
    Ok(Some((pack, catalog)))
}

type Mapping = BTreeMap<String, String>;

struct Session<R> {
    input: R,
    interactive: bool,
    path: PathBuf,
    scope: String,
    pending: Mapping,
    resolved: Mapping,
}

impl<R: BufRead> Session<R> {
    fn read(&mut self, prompt: &str) -> Result<String, String> {
        eprint!("{prompt} ");
        io::stderr().flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        if self.input.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("input closed; run cancelled".into());
        }
        Ok(line.trim().to_lowercase())
    }

    fn confirm(&mut self, prompt: &str, default: bool) -> Result<bool, String> {
        loop {
            match self.read(prompt)?.as_str() {
                "" => return Ok(default),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => eprintln!("Enter y or n."),
            }
        }
    }

    fn mappings(&self) -> Result<Mapping, String> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Mapping::new()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn resolve(
        &mut self,
        flag: &str,
        raw: &str,
        entries: &[AssetEntry],
        alias: Option<&str>,
    ) -> Result<Option<String>, String> {
        let query = raw.trim();
        if query.is_empty() || entries.iter().any(|e| e.id.eq_ignore_ascii_case(query)) {
            return Ok(None);
        }
        let mut hits: Vec<_> = entries
            .iter()
            .filter(|e| {
                e.name
                    .as_deref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(query))
            })
            .collect();
        if hits.is_empty() {
            if let Some(id) = alias {
                hits.extend(entries.iter().filter(|e| e.id == id));
            } else {
                hits = keyword_matches(entries, query);
            }
        }
        let selected = match hits.as_slice() {
            [] => return Ok(None),
            [one] => *one,
            _ => {
                let key = format!("{} --{flag} {}", self.scope, query.to_lowercase());
                let saved = self
                    .mappings()
                    .map_err(|e| format!("{}: {e}", self.path.display()))?;
                if let Some(hit) = hits.iter().find(|e| saved.get(&key) == Some(&e.id)) {
                    *hit
                } else {
                    eprintln!("--{flag} {query:?}:");
                    for (i, hit) in hits.iter().enumerate() {
                        eprintln!(
                            "  {}. {}  {}",
                            i + 1,
                            hit.id,
                            hit.name.as_deref().unwrap_or("")
                        );
                    }
                    if !self.interactive {
                        return Err(format!("ambiguous --{flag} {query:?}; pass an exact ID"));
                    }
                    let chosen = loop {
                        let answer = self.read("Choose a number (q to cancel):")?;
                        if answer == "q" {
                            return Err("run cancelled".into());
                        }
                        if let Ok(n) = answer.parse::<usize>() {
                            if (1..=hits.len()).contains(&n) {
                                break hits[n - 1];
                            }
                        }
                    };
                    if self.confirm("Remember this choice? [y/N]", false)? {
                        self.pending.insert(key, chosen.id.clone());
                    }
                    chosen
                }
            }
        };
        self.resolved
            .insert(format!("--{flag}"), selected.id.clone());
        eprintln!(
            "--{flag} {query:?} -> {}  {}",
            selected.id,
            selected.name.as_deref().unwrap_or("")
        );
        Ok(Some(selected.id.clone()))
    }

    fn finish_and_print(
        &mut self,
        bypass: bool,
        argv: impl IntoIterator<Item = OsString>,
        mut output: impl Write,
    ) -> Result<(), String> {
        self.finish(bypass)?;
        if !self.resolved.is_empty() {
            let command = rerun_command(argv, &self.resolved);
            writeln!(output, "Run again:\n{command}").map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn finish(&mut self, bypass: bool) -> Result<(), String> {
        if !self.resolved.is_empty()
            && self.interactive
            && !bypass
            && !self.confirm("Run with these parameters? [Y/n]", true)?
        {
            return Err("run cancelled".into());
        }
        if !self.pending.is_empty() {
            let mut map = self.mappings()?;
            map.append(&mut self.pending);
            let bytes = serde_json::to_vec_pretty(&map).map_err(|e| e.to_string())?;
            let tmp = self
                .path
                .with_extension(format!("{}.tmp", std::process::id()));
            let save = || -> io::Result<()> {
                if let Some(dir) = self.path.parent() {
                    fs::create_dir_all(dir)?;
                }
                let mut file = fs::File::create_new(&tmp)?;
                file.write_all(&bytes)?;
                drop(file);
                fs::rename(&tmp, &self.path)
            };
            save().map_err(|e| format!("cannot save {}: {e}", self.path.display()))?;
        }
        Ok(())
    }
}

// Keep the original executable, global flags and one-off options, including
// arguments that were not part of resource selection.
fn rerun_command(argv: impl IntoIterator<Item = OsString>, resolved: &Mapping) -> String {
    let mut argv = argv.into_iter();
    let mut words = Vec::new();
    if let Some(program) = argv.next() {
        words.push(quote(&program.to_string_lossy()));
    }
    while let Some(arg) = argv.next() {
        let arg = arg.to_string_lossy();
        if let Some(id) = resolved.get(arg.as_ref()) {
            argv.next();
            words.push(arg.into_owned());
            words.push(quote(id));
        } else if let Some((flag, id)) = arg
            .split_once('=')
            .and_then(|(flag, _)| resolved.get(flag).map(|id| (flag, id)))
        {
            words.push(quote(&format!("{flag}={id}")));
        } else {
            words.push(quote(&arg));
        }
    }
    let command = words.join(" ");
    if cfg!(windows) {
        format!("& {command}")
    } else {
        command
    }
}

fn quote(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./:-=".contains(&c))
    {
        return word.to_owned();
    }
    if cfg!(windows) {
        // PowerShell also interprets typographic apostrophes as delimiters.
        let mut quoted = String::from("'");
        for c in word.chars() {
            if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                quoted.push(c);
            }
            quoted.push(c);
        }
        quoted.push('\'');
        quoted
    } else {
        // Close the POSIX quoted segment, escape the apostrophe, then reopen.
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Command};
    use clap::Parser;

    fn session<'a>(input: &'a str, name: &str) -> Session<&'a [u8]> {
        Session {
            input: input.as_bytes(),
            interactive: true,
            path: std::env::temp_dir().join(format!("openkart-{}-{name}.json", std::process::id())),
            scope: "test".into(),
            pending: Mapping::new(),
            resolved: Mapping::new(),
        }
    }

    fn rows() -> Vec<AssetEntry> {
        [("sky", "森林"), ("sky2", "森林小径")]
            .into_iter()
            .map(|(id, name)| AssetEntry {
                id: id.into(),
                name: Some(name.into()),
            })
            .collect()
    }

    #[test]
    fn rerun_only_after_successful_search_and_confirmation() {
        for (query, input, bypass, printed, ok) in [
            ("SKY", "", false, false, true),
            ("小径", "n\n", false, false, false),
            ("小径", "y\n", false, true, true),
            ("小径", "", true, true, true),
        ] {
            let mut s = session(input, "rerun");
            let mut output = Vec::new();
            s.resolve("track", query, &rows(), None).unwrap();
            let argv = ["openkart", "--track", query, "--laps", "2"].map(OsString::from);
            assert_eq!(s.finish_and_print(bypass, argv, &mut output).is_ok(), ok);
            let text = String::from_utf8(output).unwrap();
            if printed {
                assert!(text.ends_with("openkart --track sky2 --laps 2\n"));
            } else {
                assert!(text.is_empty());
            }
        }
    }

    #[test]
    fn rerun_preserves_global_options_and_quotes_shell_arguments() {
        let argv = [
            "openkart",
            "--config",
            "rider's config",
            "run",
            "--client",
            "my data",
            "--track=road",
            "--kart",
            "exact",
            "--wrap",
            "blue",
            "--controls",
            "$(echo $HOME);*",
            "--headless",
            "--ticks",
            "10",
        ];
        let resolved = Mapping::from([
            ("--track".into(), "sky:model".into()),
            ("--wrap".into(), "coat:2".into()),
        ]);
        let command = rerun_command(argv.map(OsString::from), &resolved);
        let prefix = if cfg!(windows) {
            "& openkart --config 'rider''s config'"
        } else {
            "openkart --config 'rider'\\''s config'"
        };
        assert_eq!(command, format!("{prefix} run --client 'my data' --track=sky:model --kart exact --wrap coat:2 --controls '$(echo $HOME);*' --headless --ticks 10"));
    }

    #[test]
    fn bypass_defaults_off_and_parses_on_both_entry_points() {
        assert!(
            !Cli::try_parse_from(["openkart", "--track", "sky"])
                .unwrap()
                .run
                .bypass_param_confirm
        );
        for args in [
            vec!["openkart", "run", "--bypass-param-confirm"],
            vec!["openkart", "--bypass-param-confirm"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            let run = match cli.command {
                Some(Command::Run(args)) => args,
                _ => cli.run,
            };
            assert!(run.bypass_param_confirm);
        }
    }

    #[test]
    fn exact_id_needs_no_input_and_full_name_beats_substrings() {
        let mut s = session("", "exact");
        assert_eq!(s.resolve("track", "SKY", &rows(), None).unwrap(), None);
        s.finish(false).unwrap();
        assert_eq!(
            s.resolve("track", "森林", &rows(), None)
                .unwrap()
                .as_deref(),
            Some("sky")
        );
    }

    #[test]
    fn unique_keyword_confirms_once_and_handles_eof_cancel_and_bypass() {
        for (input, bypass, ok) in [
            ("\n", false, true),
            ("n\n", false, false),
            ("", false, false),
            ("", true, true),
        ] {
            let mut s = session(input, "unique");
            for flag in ["track", "wrap"] {
                assert_eq!(
                    s.resolve(flag, "小径", &rows(), None).unwrap().as_deref(),
                    Some("sky2")
                );
            }
            assert_eq!(s.finish(bypass).is_ok(), ok);
        }
    }

    #[test]
    fn choose_save_reuse_and_reject_stale_or_unrelated_mappings() {
        let mut s = session("0\n3\n2\ny\n", "saved");
        assert_eq!(
            s.resolve("track", "森", &rows(), None).unwrap().as_deref(),
            Some("sky2")
        );
        s.finish(true).unwrap();
        let mut next = session("", "saved");
        next.interactive = false;
        assert_eq!(
            next.resolve("track", "森", &rows(), None)
                .unwrap()
                .as_deref(),
            Some("sky2")
        );
        assert!(next.resolve("kart", "森", &rows(), None).is_err());
        let mut changed = rows();
        changed[1].id = "other".into();
        assert!(next.resolve("track", "森", &changed, None).is_err());
        next.scope = "other".into();
        assert!(next.resolve("track", "森", &rows(), None).is_err());
        fs::remove_file(next.path).unwrap();
    }

    #[test]
    fn declining_save_or_launch_leaves_no_mapping() {
        for input in ["1\n\ny\n", "2\ny\nn\n"] {
            let mut s = session(input, "cancel");
            s.resolve("track", "森", &rows(), None).unwrap();
            assert_eq!(s.finish(false).is_ok(), input.ends_with("y\n"));
            assert!(!s.path.exists());
        }
    }

    #[test]
    fn automation_disables_prompts_even_on_a_terminal() {
        let mut args = Cli::try_parse_from(["openkart", "--track", "森"])
            .unwrap()
            .run;
        assert!(can_prompt(&args, false, true));
        assert!(!can_prompt(&args, true, true));
        assert!(!can_prompt(&args, false, false));
        args.headless = true;
        assert!(!can_prompt(&args, false, true));
        args.headless = false;
        args.screenshot = Some("frame.png".into());
        assert!(!can_prompt(&args, false, true));
    }

    #[test]
    fn ranked_keywords_keep_unique_hits_and_prompt_for_tied_classes() {
        let mut entries = rows();
        entries[0].name = Some("城镇 高速公路".into());
        entries[1].name = Some("城镇大高速公路".into());
        let mut s = session("1\nn\n", "ranked");
        s.interactive = false;
        for q in ["城镇高速公路", "城镇高速", "城镇 高"] {
            assert_eq!(
                s.resolve("track", q, &entries, None).unwrap().as_deref(),
                Some("sky")
            );
        }
        assert_eq!(
            s.resolve("track", "高速", &entries, Some("sky2"))
                .unwrap()
                .as_deref(),
            Some("sky2")
        );
        entries.reverse();
        assert!(s
            .resolve("track", "城高路", &entries, None)
            .unwrap_err()
            .contains("ambiguous"));
        s.interactive = true;
        assert_eq!(
            s.resolve("track", "城高路", &entries, None)
                .unwrap()
                .as_deref(),
            Some("sky")
        );
        s.finish(true).unwrap();
    }

    #[test]
    fn noninteractive_never_reads_or_guesses() {
        let mut s = session("1\ny\n", "script");
        s.interactive = false;
        assert!(s.resolve("track", "森", &rows(), None).is_err());
        assert!(s.resolve("track", "小径", &rows(), None).unwrap().is_some());
        s.finish(false).unwrap();
        assert_eq!(s.input, b"1\ny\n");
    }
}
