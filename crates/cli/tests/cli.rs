use openkart_cli::config::{load_config_file, AudioConfig, ConfigFile};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "openkart-cli-it-{}-{id}-{label}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn openkart<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(args)
        .env_remove("OPENKART_CONFIG")
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn assert_ok(output: &Output) {
    assert!(
        output.status.success(),
        "command failed\nstdout:\n{}\nstderr:\n{}",
        stdout(output),
        stderr(output)
    );
}

fn shown_value(output: &Output) -> serde_yaml::Value {
    assert_ok(output);
    serde_yaml::from_str(&stdout(output)).unwrap()
}

#[test]
#[ignore = "requires a desktop GPU and OPENKART_TEST_P3563_DATA"]
fn desktop_best_ghost_records_and_replays_with_cosmetics() {
    use openkart_runtime::{
        host::ghost::{load_best_file, CompetitionIdentity},
        RaceMode, SpeedGrade,
    };
    let data = std::env::var_os("OPENKART_TEST_P3563_DATA").unwrap();
    let temp = TempDir::new("desktop-best-ghost");
    let store = temp.path().join("ghosts");
    let best_path =
        CompetitionIdentity::new("p3553", "village_R01", SpeedGrade::Standard, 2, RaceMode::TimeAttack)
            .with_current_physics()
            .path_in(&store)
            .unwrap();
    let capture = |name, ticks, finish_tick| {
        let image = temp.path().join(name);
        let mut command = Command::new(env!("CARGO_BIN_EXE_openkart"));
        command
            .arg("--config")
            .arg(temp.path().join("config.yaml"))
            .args(["run", "--client"])
            .arg(&data)
            .args([
                "--region",
                "cn",
                "--track",
                "village_R01",
                "--kart",
                "whiteKnightXUN",
                "--character",
                "bazzi",
                "--skid-mark",
                "3",
                "--exhaust",
                "26",
                "--tail-light",
                "partsTailLamp12:2",
                "--wrap",
                "partsCoating12:17",
                "--ghost",
                "best",
                "--windowed",
                "--screenshot",
            ])
            .arg(&image)
            .env("OPENKART_GHOST_DIR", &store)
            .env("OPENKART_CAPTURE_TICKS", ticks)
            .env("OPENKART_CAPTURE_FORWARD", "187")
            .env_remove("OPENKART_CAPTURE_FINISH");
        if let Some(tick) = finish_tick {
            command.env("OPENKART_CAPTURE_FINISH", tick);
        }
        let output = command.output().unwrap();
        assert_ok(&output);
        assert!(image.metadata().unwrap().len() > 0);
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };

    let first = capture("first.png", "810", Some("790"));
    assert_eq!(first["new_record"], true);
    assert_eq!(first["ghost_status"], "saved new best record and ghost");
    assert!(first["best_ms"].as_u64().is_some_and(|ms| ms > 0));
    let mut first_ghost = load_best_file(&best_path).unwrap().unwrap();
    assert_eq!(first_ghost.info()["players"][0]["equipment"]["startSlot"], 0);
    let first_start = first_ghost.sample(0.).unwrap().position;

    let faster = capture("faster.png", "760", Some("740"));
    assert_eq!(faster["ghost_status"], "saved new best record and ghost");
    let mut faster_ghost = load_best_file(&best_path).unwrap().unwrap();
    assert_eq!(faster_ghost.info()["players"][0]["equipment"]["startSlot"], 1);
    let faster_start = faster_ghost.sample(0.).unwrap().position;
    assert!((faster_start[0] - first_start[0] - 2.).abs() < 0.05);

    let replay = capture("replay.png", "510", None);
    assert_eq!(replay["ghost_status"], "loaded local best ghost");
    assert_eq!(replay["best_ms"], faster["best_ms"]);
    assert!(replay["elapsed_ms"].as_u64().is_some_and(|ms| ms > 0));
}

#[test]
fn config_path_prints_explicit_config_path() {
    let temp = TempDir::new("path");
    let config = temp.path().join("custom.yaml");
    let output = openkart([
        OsStr::new("config"),
        OsStr::new("path"),
        OsStr::new("--config"),
        config.as_os_str(),
    ]);
    assert_ok(&output);
    assert_eq!(stdout(&output).trim(), config.display().to_string());
}

#[test]
fn config_init_show_path_round_trip_and_force_overwrite() {
    let temp = TempDir::new("roundtrip");
    let config = temp.path().join("nested").join("config.yaml");
    let client = temp.path().join("packs").join("Data");
    let init = openkart([
        OsStr::new("config"),
        OsStr::new("init"),
        OsStr::new("--config"),
        config.as_os_str(),
        OsStr::new("--client"),
        client.as_os_str(),
        OsStr::new("--track"),
        OsStr::new("myTrack"),
        OsStr::new("--kart"),
        OsStr::new("myKart"),
        OsStr::new("--character"),
        OsStr::new("myDriver"),
        OsStr::new("--speed"),
        OsStr::new("S2"),
        OsStr::new("--mode"),
        OsStr::new("infinite-boost"),
        OsStr::new("--ghost"),
        OsStr::new("off"),
        OsStr::new("--controls"),
        OsStr::new("wasd"),
        OsStr::new("--width"),
        OsStr::new("1600"),
        OsStr::new("--height"),
        OsStr::new("900"),
        OsStr::new("--fullscreen"),
        OsStr::new("--antialiasing"),
        OsStr::new("fxaa"),
    ]);
    assert_ok(&init);
    assert!(config.exists());
    let yaml = fs::read_to_string(&config).unwrap();
    for one_off in ["headless", "ticks", "search", "json", "laps"] {
        assert!(
            !yaml.contains(one_off),
            "one-off run flag leaked into config: {one_off}\n{yaml}"
        );
    }
    let loaded = load_config_file(&config).unwrap().unwrap();
    assert_eq!(loaded.client, Some(client.clone()));
    assert_eq!(loaded.defaults.track.as_deref(), Some("myTrack"));
    assert_eq!(loaded.defaults.kart.as_deref(), Some("myKart"));
    assert_eq!(loaded.defaults.character.as_deref(), Some("myDriver"));
    assert_eq!(loaded.defaults.speed.as_deref(), Some("s2"));
    assert_eq!(loaded.defaults.mode.as_deref(), Some("infinite-boost"));
    assert_eq!(loaded.defaults.ghost.as_deref(), Some("off"));
    let video = loaded.video.as_ref().unwrap();
    assert_eq!(video.width, 1600);
    assert_eq!(video.height, 900);
    assert!(video.fullscreen);
    assert_eq!(video.antialiasing.as_str(), "fxaa");
    assert!(loaded.audio.bgm_enabled);
    assert!(loaded.audio.fx_enabled);
    assert!(!loaded.audio.road_sound);
    assert_eq!(loaded.audio, AudioConfig::default());
    assert_eq!(loaded.controls.active, "wasd");
    assert!(loaded.controls.profiles.contains_key("default"));
    assert!(loaded.controls.profiles.contains_key("wasd"));

    let path = openkart([
        OsStr::new("config"),
        OsStr::new("path"),
        OsStr::new("--config"),
        config.as_os_str(),
    ]);
    assert_ok(&path);
    assert_eq!(stdout(&path).trim(), config.display().to_string());

    let show = openkart([
        OsStr::new("config"),
        OsStr::new("show"),
        OsStr::new("--config"),
        config.as_os_str(),
    ]);
    let shown = shown_value(&show);
    assert_eq!(
        shown["config"].as_str(),
        Some(config.display().to_string().as_str())
    );
    assert_eq!(shown["defaults"]["laps"], serde_yaml::Value::Null);
    assert_eq!(shown["defaults"]["speed"].as_str(), Some("s2"));
    assert_eq!(shown["defaults"]["mode"].as_str(), Some("infinite-boost"));
    assert_eq!(shown["defaults"]["ghost"].as_str(), Some("off"));
    assert_eq!(shown["video"]["width"].as_u64(), Some(1600));
    assert_eq!(shown["video"]["height"].as_u64(), Some(900));
    assert_eq!(shown["video"]["fullscreen"].as_bool(), Some(true));
    assert_eq!(shown["video"]["antialiasing"].as_str(), Some("fxaa"));
    assert_eq!(
        shown["audio"]["bgm_volume"].as_f64(),
        Some(AudioConfig::default().bgm_volume)
    );
    assert_eq!(shown["controls"]["active"].as_str(), Some("wasd"));
    assert!(shown["controls"]["profiles"]["default"].is_mapping());
    assert!(shown["controls"]["profiles"]["wasd"].is_mapping());
    let shown_file = ConfigFile::parse(&stdout(&show), &config).unwrap();
    assert_eq!(shown_file.client, Some(client.clone()));
    assert_eq!(shown_file.defaults.track.as_deref(), Some("myTrack"));
    assert_eq!(shown_file.defaults.kart.as_deref(), Some("myKart"));
    assert_eq!(shown_file.defaults.character.as_deref(), Some("myDriver"));
    assert_eq!(shown_file.defaults.speed.as_deref(), Some("s2"));
    assert_eq!(shown_file.defaults.mode.as_deref(), Some("infinite-boost"));
    assert_eq!(shown_file.defaults.ghost.as_deref(), Some("off"));
    assert_eq!(shown_file.video.as_ref().unwrap().width, 1600);
    assert_eq!(shown_file.video.as_ref().unwrap().height, 900);

    let duplicate = openkart([
        OsStr::new("config"),
        OsStr::new("init"),
        OsStr::new("--config"),
        config.as_os_str(),
        OsStr::new("--client"),
        client.as_os_str(),
    ]);
    assert!(!duplicate.status.success());
    assert!(stderr(&duplicate).contains("--force"));
    assert_eq!(
        load_config_file(&config).unwrap().unwrap().client,
        Some(client)
    );

    let other_client = temp.path().join("packs").join("Other");
    let forced = openkart([
        OsStr::new("config"),
        OsStr::new("init"),
        OsStr::new("--config"),
        config.as_os_str(),
        OsStr::new("--client"),
        other_client.as_os_str(),
        OsStr::new("--kart"),
        OsStr::new("otherKart"),
        OsStr::new("--force"),
    ]);
    assert_ok(&forced);
    let loaded = load_config_file(&config).unwrap().unwrap();
    assert_eq!(loaded.client, Some(other_client));
    assert_eq!(loaded.defaults.kart.as_deref(), Some("otherKart"));
    assert_eq!(loaded.defaults.track, None);
    assert_eq!(loaded.defaults.character, None);
    assert_eq!(loaded.defaults.mode.as_deref(), Some("time-attack"));
    assert_eq!(loaded.defaults.ghost.as_deref(), Some("off"));
}

#[test]
fn config_show_on_missing_file_reports_builtin_defaults() {
    let temp = TempDir::new("missing");
    let config = temp.path().join("does-not-exist.yaml");
    let show = openkart([
        OsStr::new("config"),
        OsStr::new("show"),
        OsStr::new("--config"),
        config.as_os_str(),
    ]);
    let shown = shown_value(&show);
    assert_eq!(
        shown["config"].as_str(),
        Some(config.display().to_string().as_str())
    );
    assert!(shown["client"].is_null());
    assert_eq!(shown["defaults"]["track"].as_str(), None);
    assert_eq!(shown["defaults"]["laps"], serde_yaml::Value::Null);
    assert_eq!(shown["defaults"]["speed"], serde_yaml::Value::Null);
    assert_eq!(shown["defaults"]["mode"].as_str(), Some("time-attack"));
    assert_eq!(shown["defaults"]["ghost"].as_str(), Some("off"));
    assert_eq!(shown["video"]["width"].as_u64(), Some(1280));
    assert_eq!(shown["video"]["height"].as_u64(), Some(720));
    assert_eq!(shown["video"]["fullscreen"].as_bool(), Some(false));
    assert_eq!(shown["video"]["antialiasing"].as_str(), Some("off"));
    assert_eq!(shown["video"]["boost_blur"].as_bool(), Some(false));
    assert_eq!(shown["video"]["adaptive_fov"].as_bool(), Some(false));
    assert_eq!(shown["video"]["z7_head_effect"].as_bool(), Some(true));
    assert_eq!(shown["video"]["display_filter"].as_str(), Some("off"));
    let audio = AudioConfig::default();
    assert_eq!(
        shown["audio"]["bgm_enabled"].as_bool(),
        Some(audio.bgm_enabled)
    );
    assert_eq!(
        shown["audio"]["bgm_volume"].as_f64(),
        Some(audio.bgm_volume)
    );
    assert_eq!(
        shown["audio"]["fx_enabled"].as_bool(),
        Some(audio.fx_enabled)
    );
    assert_eq!(shown["audio"]["fx_volume"].as_f64(), Some(audio.fx_volume));
    assert_eq!(
        shown["audio"]["road_sound"].as_bool(),
        Some(audio.road_sound)
    );
    assert_eq!(shown["controls"]["active"].as_str(), Some("default"));
    assert!(shown["controls"]["profiles"]["default"].is_mapping());
    assert!(shown["controls"]["profiles"]["wasd"].is_mapping());
}

#[test]
fn config_path_precedence_cli_over_env_and_home() {
    let temp = TempDir::new("precedence");
    let home = temp.path().join("home");
    let env_config = temp.path().join("env.yaml");
    let cli_config = temp.path().join("cli.yaml");

    let home_only = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(["config", "path"])
        .env_remove("OPENKART_CONFIG")
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .unwrap();
    assert_ok(&home_only);
    assert_eq!(
        stdout(&home_only).trim(),
        home.join(".openkart")
            .join("config.yaml")
            .display()
            .to_string()
    );

    let with_env = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(["config", "path"])
        .env("OPENKART_CONFIG", &env_config)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .unwrap();
    assert_ok(&with_env);
    assert_eq!(stdout(&with_env).trim(), env_config.display().to_string());

    let with_cli = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args([
            OsStr::new("--config"),
            cli_config.as_os_str(),
            OsStr::new("config"),
            OsStr::new("path"),
        ])
        .env("OPENKART_CONFIG", &env_config)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .unwrap();
    assert_ok(&with_cli);
    assert_eq!(stdout(&with_cli).trim(), cli_config.display().to_string());
}

#[test]
fn config_init_uses_default_home_path_and_env_override() {
    let temp = TempDir::new("default-init");
    let home = temp.path().join("home");
    let default_client = temp.path().join("home-pack").join("Data");
    let init = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(["config", "init", "--client"])
        .arg(&default_client)
        .env_remove("OPENKART_CONFIG")
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .unwrap();
    assert_ok(&init);
    let default_file = home.join(".openkart").join("config.yaml");
    assert!(default_file.exists(), "default config was not created");
    assert_eq!(
        load_config_file(&default_file).unwrap().unwrap().client,
        Some(default_client.clone())
    );

    let env_config = temp.path().join("env").join("custom.yaml");
    let env_client = temp.path().join("env-pack").join("Data");
    let init_env = Command::new(env!("CARGO_BIN_EXE_openkart"))
        .args(["config", "init", "--client"])
        .arg(&env_client)
        .env("OPENKART_CONFIG", &env_config)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .output()
        .unwrap();
    assert_ok(&init_env);
    assert!(env_config.exists());
    assert_eq!(
        load_config_file(&env_config).unwrap().unwrap().client,
        Some(env_client)
    );
    // The default file must remain untouched by the env-overridden init.
    assert_eq!(
        load_config_file(&default_file).unwrap().unwrap().client,
        Some(default_client)
    );
}

#[test]
fn list_without_client_prints_actionable_setup_error() {
    let temp = TempDir::new("list-no-client");
    let config = temp.path().join("missing.yaml");
    let output = openkart([
        OsStr::new("list"),
        OsStr::new("tracks"),
        OsStr::new("--config"),
        config.as_os_str(),
    ]);
    assert!(!output.status.success());
    let err = stderr(&output);
    assert!(err.contains("no client pack configured"), "{err}");
    assert!(err.contains("--client <PATH>"), "{err}");
    assert!(
        err.contains("openkart config init --client <PATH>"),
        "{err}"
    );
}

#[test]
fn list_uses_client_from_config_when_flag_is_omitted() {
    let temp = TempDir::new("list-config-client");
    let config = temp.path().join("config.yaml");
    let missing_pack = temp.path().join("missing-pack");
    let init = openkart([
        OsStr::new("config"),
        OsStr::new("init"),
        OsStr::new("--config"),
        config.as_os_str(),
        OsStr::new("--client"),
        missing_pack.as_os_str(),
    ]);
    assert_ok(&init);
    let output = openkart([
        OsStr::new("list"),
        OsStr::new("tracks"),
        OsStr::new("--config"),
        config.as_os_str(),
    ]);
    assert!(!output.status.success());
    let err = stderr(&output);
    assert!(
        err.contains(&missing_pack.display().to_string()),
        "expected configured client path in error, got: {err}"
    );
}

#[test]
fn hints_at_help_and_run_ticks_requirement() {
    let help = openkart(["--help"]);
    assert_ok(&help);
    let text = stdout(&help);
    assert!(text.contains("run"), "{text}");
    assert!(text.contains("list"), "{text}");
    assert!(text.contains("config"), "{text}");

    let temp = TempDir::new("ticks");
    let config = temp.path().join("missing.yaml");
    let output = openkart([
        OsStr::new("--config"),
        config.as_os_str(),
        OsStr::new("--ticks"),
        OsStr::new("10"),
    ]);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("--ticks requires --headless"));
}

#[test]
fn run_accepts_native_audio_smaa_and_best_ghost_and_rejects_invalid_inputs() {
    let temp = TempDir::new("honesty");

    // SMAA and best-ghost are real configured modes, not rejected values.
    let smaa_cfg = temp.path().join("smaa.yaml");
    let smaa_init = openkart([
        OsStr::new("config"),
        OsStr::new("init"),
        OsStr::new("--config"),
        smaa_cfg.as_os_str(),
        OsStr::new("--client"),
        temp.path().join("Data").as_os_str(),
        OsStr::new("--antialiasing"),
        OsStr::new("smaa"),
    ]);
    assert_ok(&smaa_init);
    let smaa_show = openkart([
        OsStr::new("config"),
        OsStr::new("show"),
        OsStr::new("--config"),
        smaa_cfg.as_os_str(),
    ]);
    let shown = shown_value(&smaa_show);
    assert_eq!(shown["video"]["antialiasing"].as_str(), Some("smaa"));

    let best_cfg = temp.path().join("best.yaml");
    let best_init = openkart([
        OsStr::new("config"),
        OsStr::new("init"),
        OsStr::new("--config"),
        best_cfg.as_os_str(),
        OsStr::new("--client"),
        temp.path().join("Data").as_os_str(),
        OsStr::new("--ghost"),
        OsStr::new("best"),
    ]);
    assert_ok(&best_init);
    let best_show = openkart([
        OsStr::new("config"),
        OsStr::new("show"),
        OsStr::new("--config"),
        best_cfg.as_os_str(),
    ]);
    let shown = shown_value(&best_show);
    assert_eq!(shown["defaults"]["ghost"].as_str(), Some("best"));

    // Running a real best-ghost configuration now reaches pack loading instead
    // of being rejected as unimplemented.
    let best_run = openkart([
        OsStr::new("--config"),
        best_cfg.as_os_str(),
        OsStr::new("--ghost"),
        OsStr::new("best"),
        OsStr::new("--headless"),
    ]);
    assert!(!best_run.status.success());
    let best_err = stderr(&best_run);
    assert!(best_err.contains("Data"), "{best_err}");
    assert!(!best_err.contains("not supported"), "{best_err}");

    let audio_cfg = temp.path().join("audio.yaml");
    fs::write(
        &audio_cfg,
        "audio:\n  bgm_enabled: true\n  bgm_volume: 0.8\n",
    )
    .unwrap();
    let audio = openkart([
        OsStr::new("--config"),
        audio_cfg.as_os_str(),
        OsStr::new("--headless"),
    ]);
    assert!(!audio.status.success());
    let err = stderr(&audio);
    assert!(err.contains("no client pack configured"), "{err}");
    assert!(!err.contains("native audio"), "{err}");

    let bad_audio_cfg = temp.path().join("bad-audio.yaml");
    fs::write(&bad_audio_cfg, "audio:\n  bgm_volume: 1.5\n").unwrap();
    let bad_audio = openkart([
        OsStr::new("--config"),
        bad_audio_cfg.as_os_str(),
        OsStr::new("--headless"),
    ]);
    assert!(!bad_audio.status.success());
    assert!(
        stderr(&bad_audio).contains("audio.bgm_volume"),
        "{}",
        stderr(&bad_audio)
    );

    let empty_cfg = temp.path().join("empty.yaml");
    let ghost_file = openkart([
        OsStr::new("--config"),
        empty_cfg.as_os_str(),
        OsStr::new("--ghost"),
        OsStr::new("demo.ksv"),
        OsStr::new("--headless"),
    ]);
    assert!(!ghost_file.status.success());
    assert!(
        stderr(&ghost_file).contains("demo.ksv"),
        "{}",
        stderr(&ghost_file)
    );

    // A present but corrupt KSV file also fails loudly with its path.
    let bad_ksv = temp.path().join("bad.ksv");
    fs::write(&bad_ksv, b"not a KSV file").unwrap();
    let corrupt = openkart([
        OsStr::new("--config"),
        empty_cfg.as_os_str(),
        OsStr::new("--ghost"),
        bad_ksv.as_os_str(),
        OsStr::new("--headless"),
    ]);
    assert!(!corrupt.status.success());
    let err = stderr(&corrupt);
    assert!(err.contains("bad.ksv"), "{err}");
    assert!(err.contains("KSV") || err.contains("ksv"), "{err}");

    let mode_solo = openkart([
        OsStr::new("--config"),
        empty_cfg.as_os_str(),
        OsStr::new("--mode"),
        OsStr::new("speed-solo"),
        OsStr::new("--headless"),
    ]);
    assert!(!mode_solo.status.success());
    assert!(
        stderr(&mode_solo).contains("speed-solo"),
        "{}",
        stderr(&mode_solo)
    );
}

#[test]
fn speed_channel_help_and_config_init_cover_all_clean_room_grades() {
    let help = openkart([OsStr::new("run"), OsStr::new("--help")]);
    assert_ok(&help);
    let text = stdout(&help);
    for grade in [
        "standard", "s0", "s1", "s2", "s3", "s4", "s5", "infinite", "s8", "beginner", "l1", "l2",
        "l3", "pro", "rookie", "cn-retro", "kr-retro",
    ] {
        assert!(text.contains(grade), "run help is missing {grade}:\n{text}");
    }
    let temp = TempDir::new("speed-grades");
    for (grade, canonical) in [
        ("beginner", "beginner"),
        ("PRO", "pro"),
        ("Infinite", "infinite"),
        ("S4", "s4"),
        ("s8", "s8"),
    ] {
        let config = temp.path().join(format!("{grade}.yaml"));
        let init = openkart([
            OsStr::new("config"),
            OsStr::new("init"),
            OsStr::new("--config"),
            config.as_os_str(),
            OsStr::new("--client"),
            temp.path().join("Data").as_os_str(),
            OsStr::new("--speed"),
            OsStr::new(grade),
        ]);
        assert_ok(&init);
        let loaded = load_config_file(&config).unwrap().unwrap();
        assert_eq!(loaded.defaults.speed.as_deref(), Some(canonical), "{grade}");
    }
}
