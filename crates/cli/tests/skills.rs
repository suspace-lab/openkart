//! Exercise the installed file and guide with isolated homes and no Data pack.
use clap::{CommandFactory, Parser};
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn invoke(root: &Path, args: &[&str], status: i32) -> String {
    invoke_with_env(root, args, status, &[])
}

fn invoke_with_env(root: &Path, args: &[&str], status: i32, vars: &[(&str, &Path)]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(args)
        .current_dir(root)
        .env_remove("HOME")
        .env_remove("USERPROFILE")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("PI_CODING_AGENT_DIR")
        .env_remove("DSH_HOME")
        .envs(vars.iter().copied())
        .env("OPENKART_CONFIG", root.join("broken.yaml"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(status), "{args:?}: {out:?}");
    let (data, empty) = if status == 0 {
        (out.stdout, out.stderr)
    } else {
        (out.stderr, out.stdout)
    };
    assert!(empty.is_empty(), "{args:?}: {empty:?}");
    String::from_utf8(data).unwrap()
}

#[test]
fn default_install_writes_only_the_shared_user_skill_and_preserves_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let home = root.join("test home");
    let vars = [("HOME", home.as_path()), ("USERPROFILE", home.as_path())];
    let args = ["skills", "install"];
    let path = home
        .join(".agents")
        .join("skills")
        .join("openkart")
        .join("SKILL.md");
    let stub = invoke(root, &["skills", "get", "--stub"], 0);
    let output = invoke_with_env(root, &args, 0, &vars);
    assert_eq!(
        output.lines().next().unwrap(),
        format!("Installed {}", path.display())
    );
    assert!(output.contains("--harness claude") && output.contains("--harness workbuddy"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&home).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), stub);
    assert!(invoke_with_env(root, &args, 0, &vars).starts_with("Unchanged "));
    fs::write(&path, "mine").unwrap();
    assert!(invoke_with_env(root, &args, 1, &vars).contains("skills get --stub"));
    assert_eq!(fs::read_to_string(path).unwrap(), "mine");
}

#[cfg(unix)]
#[test]
fn terminal_menu_selects_only_requested_agents() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new("python3")
        .current_dir(tmp.path())
        .env("HOME", tmp.path())
        .args([
            "-c",
            include_str!("support/skills_menu.py"),
            env!("CARGO_BIN_EXE_openkart"),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn user_presets_require_the_platform_home_even_when_the_other_is_set() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (key, other) = if cfg!(windows) {
        ("USERPROFILE", "HOME")
    } else {
        ("HOME", "USERPROFILE")
    };
    let args = ["skills", "install", "--harness", "pi"];
    let home = root.join("chosen profile");
    let wrong = root.join("other");
    assert!(invoke_with_env(root, &args, 1, &[(other, &wrong)]).contains(key));
    for value in ["", "relative"] {
        assert!(
            invoke_with_env(root, &args, 1, &[(key, Path::new(value)), (other, &wrong)])
                .contains(key)
        );
    }
    invoke_with_env(root, &args, 0, &[(key, &home), (other, &wrong)]);
    assert!(home.join(".pi/agent/skills/openkart/SKILL.md").is_file());
    assert!(!wrong.exists());
}

#[test]
fn deepseek_project_requires_the_actual_git_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let sub = root.join("nested");
    fs::create_dir(&sub).unwrap();
    fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
    let args = ["skills", "install", "--project", "--harness", "deepseek"];
    assert!(invoke(&sub, &args, 1).contains("run --project"));
    assert!(!sub.join(".dsh").exists() && !root.join(".dsh").exists());
    let shared = invoke(&sub, &["skills", "install", "--project"], 0);
    assert!(shared.contains("DeepSeek reads project skills only at the repository root"));
    assert!(sub.join(".agents/skills/openkart/SKILL.md").is_file());
    assert!(!root.join(".agents").exists());
    invoke(root, &args, 0);
    assert!(root.join(".dsh/skills/openkart/SKILL.md").is_file());
}

#[test]
fn active_build_supplies_the_guide_without_rewriting_existing_skills() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let personal = root.join(".dsh/skills/openkart/SKILL.md");
    fs::create_dir_all(personal.parent().unwrap()).unwrap();
    let custom = "---\nname: openkart\n---\nLocal instructions\n";
    fs::write(&personal, custom).unwrap();
    let vars = [("HOME", root), ("USERPROFILE", root)];
    invoke_with_env(root, &["skills", "install"], 0, &vars);
    let shared = root.join(".agents/skills/openkart/SKILL.md");
    let bundled = include_bytes!("../skills/openkart/SKILL.md");
    assert_eq!(fs::read(&shared).unwrap(), bundled);
    // Simulate a previous build on PATH and an older or customized entry.
    // The selected executable must supply its own guide regardless of either.
    fs::write(
        root.join(format!("openkart{}", std::env::consts::EXE_SUFFIX)),
        "old",
    )
    .unwrap();
    fs::write(&shared, "older entry").unwrap();
    let guide = invoke_with_env(
        root,
        &["skills", "get"],
        0,
        &[("PATH", root), ("HOME", root), ("USERPROFILE", root)],
    );
    assert!(guide.contains(include_str!("../skills/openkart/references/race.md")));
    assert!(!guide.contains("Local instructions"));
    invoke_with_env(root, &["skills", "install"], 1, &vars);
    invoke_with_env(
        root,
        &["skills", "install", "--harness", "deepseek"],
        1,
        &vars,
    );
    assert_eq!(fs::read_to_string(shared).unwrap(), "older entry");
    assert_eq!(fs::read_to_string(personal).unwrap(), custom);
}

#[test]
fn harness_paths_are_scoped_to_home_or_current_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // The temporary directory may itself be inside a Git checkout.
    fs::create_dir(root.join(".git")).unwrap();
    let home = root.join("home");
    let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let stub = invoke(root, &["skills", "get", "--stub"], 0);
    for (name, user, project) in [
        ("codex", ".agents", ".agents"),
        ("claude", ".claude", ".claude"),
        ("pi", ".pi/agent", ".pi"),
        ("deepseek", ".dsh", ".dsh"),
        ("workbuddy", ".workbuddy", ".codebuddy"),
    ] {
        let mut args = vec!["skills", "install", "--harness", name];
        invoke_with_env(root, &args, 0, &[(home_var, &home)]);
        let skill = "skills/openkart/SKILL.md";
        assert_eq!(
            fs::read_to_string(home.join(user).join(skill)).unwrap(),
            stub
        );
        let path = root.join(project).join(skill);
        assert!(!path.exists());
        args.push("--project");
        invoke(root, &args, 0);
        assert_eq!(fs::read_to_string(path).unwrap(), stub);
    }
    assert!(invoke(root, &["skills", "install", "--project"], 0).starts_with("Unchanged "));
}

#[test]
fn custom_agent_homes_only_affect_the_selected_user_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (name, key) in [
        ("claude", "CLAUDE_CONFIG_DIR"),
        ("pi", "PI_CODING_AGENT_DIR"),
        ("deepseek", "DSH_HOME"),
    ] {
        let args = ["skills", "install", "--harness", name];
        let dir = root.join(key);
        invoke_with_env(root, &args, 0, &[(key, &dir)]);
        assert!(dir.join("skills/openkart/SKILL.md").is_file());
        assert!(invoke_with_env(root, &args, 1, &[(key, Path::new("relative"))]).contains(key));
    }
    assert!(!root.join("relative").exists());
}

#[test]
fn invalid_targets_do_not_write() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for args in [
        &["skills", "install", "dir", "--project"][..],
        &["skills", "install", "--harness", "codex", "dir"],
        &["skills", "install", "--harness", "unknown"],
        &[
            "skills",
            "install",
            "--harness",
            "pi",
            "--harness",
            "claude",
        ],
    ] {
        invoke(root, args, 2);
    }
    let bad_home = Path::new("relative");
    let vars = [("HOME", bad_home), ("USERPROFILE", bad_home)];
    assert!(invoke_with_env(root, &["skills", "install"], 1, &vars).contains("home"));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn install_is_explicit_repeatable_and_preserves_edits() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    fs::write(root.join("broken.yaml"), "[").unwrap();
    assert!(invoke(root, &["skills", "install"], 1).contains("--project"));
    invoke(root, &["--config", "broken.yaml", "skills", "get"], 2);
    invoke(
        root,
        &["skills", "install", "unused", "--config", "broken.yaml"],
        2,
    );
    let stub = invoke(root, &["skills", "get", "--stub"], 0);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    let normalized = stub.replace("\r\n", "\n");
    let header = normalized
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap()
        .0;
    let meta: Value = serde_yaml::from_str(header).unwrap();
    assert_eq!(meta["name"], "openkart");
    assert!(!meta["description"].as_str().unwrap().trim().is_empty());

    for dir in [".agents/skills", "custom agent/skills", "codex"] {
        let args = ["skills", "install", dir];
        let path = root.join(dir).join("openkart/SKILL.md");
        invoke(root, &args, 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), stub);
        let sibling = path.with_file_name("notes.md");
        fs::write(&sibling, "mine").unwrap();
        let before = path.metadata().unwrap().modified().unwrap();
        invoke(root, &args, 0);
        assert_eq!(path.metadata().unwrap().modified().unwrap(), before);
        let edited = stub.replacen("openkart", "my-skill", 1);
        fs::write(&path, &edited).unwrap();
        assert!(invoke(root, &args, 1).contains("skills get --stub"));
        assert_eq!(fs::read_to_string(path).unwrap(), edited);
        assert_eq!(fs::read_to_string(sibling).unwrap(), "mine");
    }
}

#[test]
fn deepseek_installs_the_same_topics_as_the_cli_and_repairs_missing_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join(".git")).unwrap();
    let install = ["skills", "install", "--project", "--harness", "deepseek"];
    invoke(root, &install, 0);
    let dir = root.join(".dsh/skills/openkart");
    let entry = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    let guide = invoke(root, &["skills", "get"], 0);
    let refs = dir.join("references");
    let get: Value =
        serde_json::from_str(&invoke(root, &["schema", "--command", "skills.get"], 0)).unwrap();
    let topics = get["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "--topic")
        .unwrap()["enum"]
        .as_array()
        .unwrap();
    assert_eq!(fs::read_dir(&refs).unwrap().count(), topics.len());
    for topic in topics {
        let topic = topic.as_str().unwrap();
        let page = invoke(root, &["skills", "get", "--topic", topic], 0);
        assert_eq!(
            page,
            fs::read_to_string(refs.join(format!("{topic}.md"))).unwrap()
        );
        if topic == "index" {
            assert!(entry.contains("openkart skills get --topic index"));
        } else {
            assert!(entry.contains(&format!("(references/{topic}.md)")));
        }
        assert!(!entry.contains(&page));
        assert_eq!(guide.matches(&page).count(), 1);
    }
    invoke(root, &["skills", "get", "--topic", "../race"], 2);
    invoke(root, &["skills", "get", "--stub", "--topic", "race"], 2);

    let race = refs.join("race.md");
    let profile = refs.join("profile.md");
    fs::remove_file(&race).unwrap();
    fs::write(&profile, "custom").unwrap();
    assert!(invoke(root, &install, 1).contains("skills get --topic profile"));
    assert_eq!(fs::read_to_string(&profile).unwrap(), "custom");
    assert!(!race.exists());
    fs::remove_file(profile).unwrap();
    assert!(invoke(root, &install, 0).starts_with("Installed "));
    assert_eq!(
        fs::read_to_string(race).unwrap(),
        include_str!("../skills/openkart/references/race.md")
    );
    assert!(invoke(root, &install, 0).starts_with("Unchanged "));
}

#[cfg(unix)]
#[test]
fn install_does_not_follow_skill_links() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let dir = root.join("openkart");
    let target = root.join("other");
    let args = ["skills", "install", "."];
    fs::create_dir(&target).unwrap();
    symlink(&target, root.join(".agents")).unwrap();
    invoke(root, &["skills", "install", "--project"], 1);
    assert!(!target.join("skills").exists());
    symlink(&target, &dir).unwrap();
    invoke(root, &args, 1);
    assert!(!target.join("SKILL.md").exists());
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    let refs = dir.join("references");
    symlink(&target, &refs).unwrap();
    invoke(root, &args, 1);
    assert!(!target.join("race.md").exists());
    fs::remove_file(&refs).unwrap();
    fs::create_dir(&refs).unwrap();
    symlink(target.join("missing"), refs.join("race.md")).unwrap();
    invoke(root, &args, 1);
    assert!(!dir.join("SKILL.md").exists());
    fs::remove_file(refs.join("race.md")).unwrap();
    symlink(target.join("missing"), dir.join("SKILL.md")).unwrap();
    invoke(root, &args, 1);
    assert!(dir.join("SKILL.md").is_symlink());
    assert!(!target.join("missing").exists());
}

#[test]
fn ordinary_race_examples_are_reversible_previews() {
    let tmp = tempfile::tempdir().unwrap();
    let guide = invoke(tmp.path(), &["skills", "get"], 0);
    let mut previews = BTreeSet::new();
    let mut launches = Vec::new();
    for line in guide.split('`').skip(1).step_by(2) {
        let Some(args) = line.strip_prefix("openkart run ") else {
            continue;
        };
        let argv: Vec<_> = args.split_whitespace().collect();
        if argv.iter().any(|arg| {
            matches!(
                *arg,
                "--help" | "--story" | "--connect" | "--plan" | "--screenshot"
            )
        }) {
            continue;
        }
        if let Some(live) = argv.strip_prefix(&["--dry-run"]) {
            assert!(
                live.contains(&"--one-shot") ^ live.windows(2).any(|p| p == ["--config", "YAML"]),
                "expected one explicit settings source: {live:?}"
            );
            // Every preview must be a complete, parseable launch after removing one flag.
            openkart_cli::Cli::try_parse_from(
                ["openkart", "run"].into_iter().chain(live.iter().copied()),
            )
            .unwrap();
            previews.insert(live.to_vec());
        } else {
            launches.push(argv);
        }
    }
    for launch in launches {
        assert!(
            previews.contains(&launch),
            "missing matching preview: {launch:?}"
        );
    }
    for option in [
        "--config",
        "--one-shot",
        "--headless",
        "--local-player",
        "--record",
        "--parts",
        "--profile",
    ] {
        assert!(
            previews.iter().any(|args| args.contains(&option)),
            "missing {option}"
        );
    }
}

#[test]
fn guide_routes_every_public_command_and_examples_parse() {
    openkart_cli::Cli::command().debug_assert();
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let stub = invoke(root, &["skills", "get", "--stub"], 0);
    let guide = invoke(root, &["skills", "get"], 0).replace("\r\n", "\n");
    assert!(guide.starts_with(concat!("# OpenKart ", env!("CARGO_PKG_VERSION"), "\n")));
    assert!(stub.contains("`openkart skills get`"));
    for hint in [
        "OPENKART_GHOST_DIR",
        "`client`",
        "`region`",
        "$HOME/.local/bin/openkart",
        r"%LOCALAPPDATA%\OpenKart\bin\openkart.exe",
        "OPENKART_INSTALL_DIR",
        "install.ps1",
        "install.sh",
    ] {
        assert!(stub.contains(hint), "stub is missing {hint:?}");
    }
    for hint in [
        "--story list",
        "--connect HOST:PORT",
        "--record FILE",
        "api replay inspect --file FILE",
        "$HOME/.local/bin/openkart",
        r"%LOCALAPPDATA%\OpenKart\bin\openkart.exe",
        "OPENKART_INSTALL_DIR",
        "--kart-item-id",
        "api.config.patch",
    ] {
        assert!(guide.contains(hint), "guide is missing {hint:?}");
    }

    // Require a real example or schema lookup in the indicated workflow.
    // The generated index itself cannot count as documentation coverage.
    let schema: Value = serde_json::from_str(&invoke(root, &["schema"], 0)).unwrap();
    let index = invoke(root, &["skills", "get", "--topic", "index"], 0);
    let mut pages = std::collections::BTreeMap::new();
    let entries = schema["commands"].as_array().unwrap();
    assert_eq!(
        index.lines().filter(|line| line.starts_with("- `")).count(),
        entries.len()
    );
    for entry in entries {
        let path = entry["path"].as_str().unwrap();
        let prefix = format!("- `{path}` · ");
        let line = index
            .lines()
            .find_map(|l| l.strip_prefix(&prefix))
            .unwrap_or_else(|| panic!("missing {path}"));
        let (topic, summary) = line.split_once(" · ").unwrap();
        assert_eq!(entry["summary"], summary);
        let page = pages
            .entry(topic)
            .or_insert_with(|| invoke(root, &["skills", "get", "--topic", topic], 0));
        let command = format!("openkart {}", path.replace('.', " "));
        let lookup = format!("openkart schema --command {path}");
        assert!(
            page.split('`').skip(1).step_by(2).any(|code| {
                code == lookup
                    || code == command
                    || code
                        .strip_prefix(&command)
                        .is_some_and(|rest| rest.starts_with(' '))
            }),
            "{topic} needs an example or schema lookup for {path}"
        );
    }

    // Keep examples as complete inline argv with single-token placeholders.
    // Parse every example, executing only offline schema lookups.
    for doc in [&stub, &guide] {
        for code in doc.split('`').skip(1).step_by(2) {
            if code.starts_with("docs/") {
                assert!(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../..")
                        .join(code)
                        .is_file(),
                    "{code}"
                );
            }
            if !code.starts_with("openkart ") {
                continue;
            }
            let argv: Vec<_> = code.split_whitespace().collect();
            if let Err(err) = openkart_cli::Cli::try_parse_from(&argv) {
                assert_eq!(err.exit_code(), 0, "{code}: {err}");
            }
            let args = &argv[1..];
            if args[0] == "schema" {
                invoke(root, args, 0);
            }
        }
    }
}
