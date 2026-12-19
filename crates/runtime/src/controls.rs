//! Keyboard binding configuration and W3C UI Events key-name resolution.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
pub use winit::keyboard::KeyCode;

pub const ACTIONS: [&str; 9] = [
    "accelerate",
    "brake",
    "left",
    "right",
    "drift",
    "boost",
    "reorder",
    "instant",
    "reset",
];
pub const DEFAULT_PROFILE_NAME: &str = "default";
pub const WASD_PROFILE_NAME: &str = "wasd";

const KEY_TABLE: &[(&str, KeyCode)] = &[
    ("Backquote", KeyCode::Backquote),
    ("Backslash", KeyCode::Backslash),
    ("BracketLeft", KeyCode::BracketLeft),
    ("BracketRight", KeyCode::BracketRight),
    ("Comma", KeyCode::Comma),
    ("Digit0", KeyCode::Digit0),
    ("Digit1", KeyCode::Digit1),
    ("Digit2", KeyCode::Digit2),
    ("Digit3", KeyCode::Digit3),
    ("Digit4", KeyCode::Digit4),
    ("Digit5", KeyCode::Digit5),
    ("Digit6", KeyCode::Digit6),
    ("Digit7", KeyCode::Digit7),
    ("Digit8", KeyCode::Digit8),
    ("Digit9", KeyCode::Digit9),
    ("Equal", KeyCode::Equal),
    ("IntlBackslash", KeyCode::IntlBackslash),
    ("IntlRo", KeyCode::IntlRo),
    ("IntlYen", KeyCode::IntlYen),
    ("KeyA", KeyCode::KeyA),
    ("KeyB", KeyCode::KeyB),
    ("KeyC", KeyCode::KeyC),
    ("KeyD", KeyCode::KeyD),
    ("KeyE", KeyCode::KeyE),
    ("KeyF", KeyCode::KeyF),
    ("KeyG", KeyCode::KeyG),
    ("KeyH", KeyCode::KeyH),
    ("KeyI", KeyCode::KeyI),
    ("KeyJ", KeyCode::KeyJ),
    ("KeyK", KeyCode::KeyK),
    ("KeyL", KeyCode::KeyL),
    ("KeyM", KeyCode::KeyM),
    ("KeyN", KeyCode::KeyN),
    ("KeyO", KeyCode::KeyO),
    ("KeyP", KeyCode::KeyP),
    ("KeyQ", KeyCode::KeyQ),
    ("KeyR", KeyCode::KeyR),
    ("KeyS", KeyCode::KeyS),
    ("KeyT", KeyCode::KeyT),
    ("KeyU", KeyCode::KeyU),
    ("KeyV", KeyCode::KeyV),
    ("KeyW", KeyCode::KeyW),
    ("KeyX", KeyCode::KeyX),
    ("KeyY", KeyCode::KeyY),
    ("KeyZ", KeyCode::KeyZ),
    ("Minus", KeyCode::Minus),
    ("Period", KeyCode::Period),
    ("Quote", KeyCode::Quote),
    ("Semicolon", KeyCode::Semicolon),
    ("Slash", KeyCode::Slash),
    ("AltLeft", KeyCode::AltLeft),
    ("AltRight", KeyCode::AltRight),
    ("Backspace", KeyCode::Backspace),
    ("CapsLock", KeyCode::CapsLock),
    ("ContextMenu", KeyCode::ContextMenu),
    ("ControlLeft", KeyCode::ControlLeft),
    ("ControlRight", KeyCode::ControlRight),
    ("Enter", KeyCode::Enter),
    ("SuperLeft", KeyCode::SuperLeft),
    ("SuperRight", KeyCode::SuperRight),
    ("ShiftLeft", KeyCode::ShiftLeft),
    ("ShiftRight", KeyCode::ShiftRight),
    ("Space", KeyCode::Space),
    ("Tab", KeyCode::Tab),
    ("Convert", KeyCode::Convert),
    ("KanaMode", KeyCode::KanaMode),
    ("Lang1", KeyCode::Lang1),
    ("Lang2", KeyCode::Lang2),
    ("Lang3", KeyCode::Lang3),
    ("Lang4", KeyCode::Lang4),
    ("Lang5", KeyCode::Lang5),
    ("NonConvert", KeyCode::NonConvert),
    ("Delete", KeyCode::Delete),
    ("End", KeyCode::End),
    ("Help", KeyCode::Help),
    ("Home", KeyCode::Home),
    ("Insert", KeyCode::Insert),
    ("PageDown", KeyCode::PageDown),
    ("PageUp", KeyCode::PageUp),
    ("ArrowDown", KeyCode::ArrowDown),
    ("ArrowLeft", KeyCode::ArrowLeft),
    ("ArrowRight", KeyCode::ArrowRight),
    ("ArrowUp", KeyCode::ArrowUp),
    ("NumLock", KeyCode::NumLock),
    ("Numpad0", KeyCode::Numpad0),
    ("Numpad1", KeyCode::Numpad1),
    ("Numpad2", KeyCode::Numpad2),
    ("Numpad3", KeyCode::Numpad3),
    ("Numpad4", KeyCode::Numpad4),
    ("Numpad5", KeyCode::Numpad5),
    ("Numpad6", KeyCode::Numpad6),
    ("Numpad7", KeyCode::Numpad7),
    ("Numpad8", KeyCode::Numpad8),
    ("Numpad9", KeyCode::Numpad9),
    ("NumpadAdd", KeyCode::NumpadAdd),
    ("NumpadBackspace", KeyCode::NumpadBackspace),
    ("NumpadClear", KeyCode::NumpadClear),
    ("NumpadClearEntry", KeyCode::NumpadClearEntry),
    ("NumpadComma", KeyCode::NumpadComma),
    ("NumpadDecimal", KeyCode::NumpadDecimal),
    ("NumpadDivide", KeyCode::NumpadDivide),
    ("NumpadEnter", KeyCode::NumpadEnter),
    ("NumpadEqual", KeyCode::NumpadEqual),
    ("NumpadHash", KeyCode::NumpadHash),
    ("NumpadMemoryAdd", KeyCode::NumpadMemoryAdd),
    ("NumpadMemoryClear", KeyCode::NumpadMemoryClear),
    ("NumpadMemoryRecall", KeyCode::NumpadMemoryRecall),
    ("NumpadMemoryStore", KeyCode::NumpadMemoryStore),
    ("NumpadMemorySubtract", KeyCode::NumpadMemorySubtract),
    ("NumpadMultiply", KeyCode::NumpadMultiply),
    ("NumpadParenLeft", KeyCode::NumpadParenLeft),
    ("NumpadParenRight", KeyCode::NumpadParenRight),
    ("NumpadStar", KeyCode::NumpadStar),
    ("NumpadSubtract", KeyCode::NumpadSubtract),
    ("Escape", KeyCode::Escape),
    ("Fn", KeyCode::Fn),
    ("FnLock", KeyCode::FnLock),
    ("PrintScreen", KeyCode::PrintScreen),
    ("ScrollLock", KeyCode::ScrollLock),
    ("Pause", KeyCode::Pause),
    ("BrowserBack", KeyCode::BrowserBack),
    ("BrowserFavorites", KeyCode::BrowserFavorites),
    ("BrowserForward", KeyCode::BrowserForward),
    ("BrowserHome", KeyCode::BrowserHome),
    ("BrowserRefresh", KeyCode::BrowserRefresh),
    ("BrowserSearch", KeyCode::BrowserSearch),
    ("BrowserStop", KeyCode::BrowserStop),
    ("Eject", KeyCode::Eject),
    ("LaunchApp1", KeyCode::LaunchApp1),
    ("LaunchApp2", KeyCode::LaunchApp2),
    ("LaunchMail", KeyCode::LaunchMail),
    ("MediaPlayPause", KeyCode::MediaPlayPause),
    ("MediaSelect", KeyCode::MediaSelect),
    ("MediaStop", KeyCode::MediaStop),
    ("MediaTrackNext", KeyCode::MediaTrackNext),
    ("MediaTrackPrevious", KeyCode::MediaTrackPrevious),
    ("Power", KeyCode::Power),
    ("Sleep", KeyCode::Sleep),
    ("AudioVolumeDown", KeyCode::AudioVolumeDown),
    ("AudioVolumeMute", KeyCode::AudioVolumeMute),
    ("AudioVolumeUp", KeyCode::AudioVolumeUp),
    ("WakeUp", KeyCode::WakeUp),
    ("Meta", KeyCode::Meta),
    ("Hyper", KeyCode::Hyper),
    ("Turbo", KeyCode::Turbo),
    ("Abort", KeyCode::Abort),
    ("Resume", KeyCode::Resume),
    ("Suspend", KeyCode::Suspend),
    ("Again", KeyCode::Again),
    ("Copy", KeyCode::Copy),
    ("Cut", KeyCode::Cut),
    ("Find", KeyCode::Find),
    ("Open", KeyCode::Open),
    ("Paste", KeyCode::Paste),
    ("Props", KeyCode::Props),
    ("Select", KeyCode::Select),
    ("Undo", KeyCode::Undo),
    ("Hiragana", KeyCode::Hiragana),
    ("Katakana", KeyCode::Katakana),
    ("F1", KeyCode::F1),
    ("F2", KeyCode::F2),
    ("F3", KeyCode::F3),
    ("F4", KeyCode::F4),
    ("F5", KeyCode::F5),
    ("F6", KeyCode::F6),
    ("F7", KeyCode::F7),
    ("F8", KeyCode::F8),
    ("F9", KeyCode::F9),
    ("F10", KeyCode::F10),
    ("F11", KeyCode::F11),
    ("F12", KeyCode::F12),
    ("F13", KeyCode::F13),
    ("F14", KeyCode::F14),
    ("F15", KeyCode::F15),
    ("F16", KeyCode::F16),
    ("F17", KeyCode::F17),
    ("F18", KeyCode::F18),
    ("F19", KeyCode::F19),
    ("F20", KeyCode::F20),
    ("F21", KeyCode::F21),
    ("F22", KeyCode::F22),
    ("F23", KeyCode::F23),
    ("F24", KeyCode::F24),
    ("F25", KeyCode::F25),
    ("F26", KeyCode::F26),
    ("F27", KeyCode::F27),
    ("F28", KeyCode::F28),
    ("F29", KeyCode::F29),
    ("F30", KeyCode::F30),
    ("F31", KeyCode::F31),
    ("F32", KeyCode::F32),
    ("F33", KeyCode::F33),
    ("F34", KeyCode::F34),
    ("F35", KeyCode::F35),
];

/// A config value that may be one key name or a list of key names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeyBinding {
    Single(String),
    List(Vec<String>),
}

impl KeyBinding {
    pub fn from_canonical(keys: Vec<String>) -> Self {
        if keys.len() == 1 {
            Self::Single(keys.into_iter().next().unwrap_or_default())
        } else {
            Self::List(keys)
        }
    }

    fn tokens(&self) -> Vec<&str> {
        match self {
            Self::Single(value) => vec![value.as_str()],
            Self::List(values) => values.iter().map(String::as_str).collect(),
        }
    }
}

/// A user-authored profile may set any subset of the eight driving actions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RawControlProfile {
    pub accelerate: Option<KeyBinding>,
    pub brake: Option<KeyBinding>,
    pub left: Option<KeyBinding>,
    pub right: Option<KeyBinding>,
    pub drift: Option<KeyBinding>,
    pub boost: Option<KeyBinding>,
    pub reorder: Option<KeyBinding>,
    pub instant: Option<KeyBinding>,
    pub reset: Option<KeyBinding>,
}

impl RawControlProfile {
    #[cfg(test)]
    fn set(&mut self, action: &str, binding: KeyBinding) -> bool {
        let slot = match action {
            "accelerate" => &mut self.accelerate,
            "brake" => &mut self.brake,
            "left" => &mut self.left,
            "right" => &mut self.right,
            "drift" => &mut self.drift,
            "boost" => &mut self.boost,
            "reorder" => &mut self.reorder,
            "instant" => &mut self.instant,
            "reset" => &mut self.reset,
            _ => return false,
        };
        *slot = Some(binding);
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlsConfig {
    pub active: String,
    pub profiles: BTreeMap<String, RawControlProfile>,
}

impl Default for ControlsConfig {
    fn default() -> Self {
        Self {
            active: DEFAULT_PROFILE_NAME.to_owned(),
            profiles: BTreeMap::new(),
        }
    }
}

impl ControlsConfig {
    /// Config-file shape containing both built-in profiles written explicitly.
    pub fn builtin() -> Self {
        let mut profiles = BTreeMap::new();
        for (name, profile) in builtin_profiles() {
            profiles.insert(
                name.to_owned(),
                RawControlProfile {
                    accelerate: Some(profile.accelerate),
                    brake: Some(profile.brake),
                    left: Some(profile.left),
                    right: Some(profile.right),
                    drift: Some(profile.drift),
                    boost: Some(profile.boost),
                    reorder: Some(profile.reorder),
                    instant: Some(profile.instant),
                    reset: Some(profile.reset),
                },
            );
        }
        Self {
            active: DEFAULT_PROFILE_NAME.to_owned(),
            profiles,
        }
    }

    pub fn with_active(&self, active: &str) -> Self {
        let mut next = self.clone();
        next.active = active.to_owned();
        next
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlProfile {
    pub accelerate: KeyBinding,
    pub brake: KeyBinding,
    pub left: KeyBinding,
    pub right: KeyBinding,
    pub drift: KeyBinding,
    pub boost: KeyBinding,
    pub reorder: KeyBinding,
    pub instant: KeyBinding,
    pub reset: KeyBinding,
}

impl ControlProfile {
    fn binding(&self, action: &str) -> &KeyBinding {
        match action {
            "accelerate" => &self.accelerate,
            "brake" => &self.brake,
            "left" => &self.left,
            "right" => &self.right,
            "drift" => &self.drift,
            "boost" => &self.boost,
            "reorder" => &self.reorder,
            "instant" => &self.instant,
            "reset" => &self.reset,
            _ => &self.accelerate,
        }
    }

    fn set(&mut self, action: &str, binding: KeyBinding) {
        match action {
            "accelerate" => self.accelerate = binding,
            "brake" => self.brake = binding,
            "left" => self.left = binding,
            "right" => self.right = binding,
            "drift" => self.drift = binding,
            "boost" => self.boost = binding,
            "reorder" => self.reorder = binding,
            "instant" => self.instant = binding,
            "reset" => self.reset = binding,
            _ => {}
        }
    }

    pub fn default_profile() -> Self {
        Self {
            accelerate: KeyBinding::List(vec!["ArrowUp".into(), "KeyO".into()]),
            brake: KeyBinding::List(vec!["ArrowDown".into(), "KeyL".into()]),
            left: KeyBinding::List(vec!["ArrowLeft".into(), "KeyK".into()]),
            right: KeyBinding::List(vec!["ArrowRight".into(), "Semicolon".into()]),
            drift: KeyBinding::List(vec!["ShiftLeft".into(), "ShiftRight".into(), "KeyW".into()]),
            boost: KeyBinding::List(vec![
                "ControlLeft".into(),
                "ControlRight".into(),
                "KeyA".into(),
            ]),
            reorder: KeyBinding::List(vec!["AltRight".into(), "KeyS".into()]),
            instant: KeyBinding::List(vec!["Space".into(), "KeyX".into()]),
            reset: KeyBinding::Single("KeyR".into()),
        }
    }

    pub fn wasd_profile() -> Self {
        Self {
            accelerate: KeyBinding::Single("KeyW".into()),
            brake: KeyBinding::Single("KeyS".into()),
            left: KeyBinding::Single("KeyA".into()),
            right: KeyBinding::Single("KeyD".into()),
            drift: KeyBinding::List(vec!["ShiftLeft".into(), "ShiftRight".into()]),
            boost: KeyBinding::Single("Space".into()),
            reorder: KeyBinding::Single("AltRight".into()),
            instant: KeyBinding::Single("KeyX".into()),
            reset: KeyBinding::Single("KeyR".into()),
        }
    }
}

fn builtin_profiles() -> Vec<(&'static str, ControlProfile)> {
    vec![
        (DEFAULT_PROFILE_NAME, ControlProfile::default_profile()),
        (WASD_PROFILE_NAME, ControlProfile::wasd_profile()),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedControls {
    pub active: String,
    pub profiles: BTreeMap<String, ControlProfile>,
}

impl Default for ResolvedControls {
    fn default() -> Self {
        Self::builtin()
    }
}

impl ResolvedControls {
    pub fn builtin() -> Self {
        Self {
            active: DEFAULT_PROFILE_NAME.to_owned(),
            profiles: builtin_profiles()
                .into_iter()
                .map(|(name, profile)| (name.to_owned(), profile))
                .collect(),
        }
    }

    pub fn resolve(config: &ControlsConfig) -> Result<Self, String> {
        let mut profiles: BTreeMap<String, ControlProfile> = builtin_profiles()
            .into_iter()
            .map(|(name, profile)| (name.to_owned(), profile))
            .collect();
        for (name, raw) in &config.profiles {
            let name = name.trim();
            if name.is_empty() {
                return Err("controls.profiles contains an empty profile name".into());
            }
            let base = profiles
                .get(name)
                .cloned()
                .unwrap_or_else(ControlProfile::default_profile);
            let mut profile = base;
            let mut explicit_keys = HashSet::new();
            for action in ACTIONS {
                let Some(binding) = raw_binding(raw, action) else {
                    continue;
                };
                let canonical = canonicalize_binding(name, action, binding)?;
                explicit_keys.extend(canonical.tokens().into_iter().map(str::to_owned));
                profile.set(action, canonical);
            }
            // Explicit bindings in older profiles take priority over newly added defaults.
            for (action, added) in [
                ("accelerate", "KeyO"),
                ("brake", "KeyL"),
                ("left", "KeyK"),
                ("right", "Semicolon"),
                ("drift", "KeyW"),
                ("boost", "KeyA"),
                ("reorder", ""),
                ("instant", ""),
            ] {
                if raw_binding(raw, action).is_none() {
                    let available = profile
                        .binding(action)
                        .tokens()
                        .into_iter()
                        .filter(|key| {
                            (!added.is_empty() && *key != added) || !explicit_keys.contains(*key)
                        })
                        .map(str::to_owned)
                        .collect();
                    profile.set(action, KeyBinding::from_canonical(available));
                }
            }
            ControlBindings::from_profile_named(&profile, name)?;
            profiles.insert(name.to_owned(), profile);
        }
        let active = config.active.trim();
        if active.is_empty() {
            return Err("controls.active must name a controls profile".into());
        }
        if !profiles.contains_key(active) {
            return Err(format!(
                "controls.active refers to unknown profile \"{active}\"; available profiles: {}",
                profiles.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(Self {
            active: active.to_owned(),
            profiles,
        })
    }

    pub fn active_profile(&self) -> &ControlProfile {
        self.profiles.get(&self.active).unwrap_or_else(|| {
            self.profiles
                .get(DEFAULT_PROFILE_NAME)
                .expect("default profile")
        })
    }

    pub fn with_active(&self, active: &str) -> Result<Self, String> {
        let active = active.trim();
        if active.is_empty() {
            return Err("--controls must name a controls profile".into());
        }
        if !self.profiles.contains_key(active) {
            return Err(format!(
                "controls profile \"{active}\" was not found; available profiles: {}",
                self.profiles.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        let mut next = self.clone();
        next.active = active.to_owned();
        Ok(next)
    }

    pub fn active_bindings(&self) -> Result<ControlBindings, String> {
        ControlBindings::from_profile(self.active_profile())
    }
}

fn raw_binding<'a>(raw: &'a RawControlProfile, action: &str) -> Option<&'a KeyBinding> {
    match action {
        "accelerate" => raw.accelerate.as_ref(),
        "brake" => raw.brake.as_ref(),
        "left" => raw.left.as_ref(),
        "right" => raw.right.as_ref(),
        "drift" => raw.drift.as_ref(),
        "boost" => raw.boost.as_ref(),
        "reorder" => raw.reorder.as_ref(),
        "instant" => raw.instant.as_ref(),
        "reset" => raw.reset.as_ref(),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlBindings {
    pub accelerate: HashSet<KeyCode>,
    pub brake: HashSet<KeyCode>,
    pub left: HashSet<KeyCode>,
    pub right: HashSet<KeyCode>,
    pub drift: HashSet<KeyCode>,
    pub boost: HashSet<KeyCode>,
    pub reorder: HashSet<KeyCode>,
    pub instant: HashSet<KeyCode>,
    pub reset: HashSet<KeyCode>,
}

impl Default for ControlBindings {
    fn default() -> Self {
        Self::from_profile(&ControlProfile::default_profile()).expect("built-in bindings are valid")
    }
}

impl ControlBindings {
    pub fn from_profile(profile: &ControlProfile) -> Result<Self, String> {
        Self::from_profile_named(profile, "selected")
    }

    fn from_profile_named(profile: &ControlProfile, profile_name: &str) -> Result<Self, String> {
        let set = |action: &str| -> Result<HashSet<KeyCode>, String> {
            let binding = profile.binding(action);
            if matches!(action, "reorder" | "instant") && binding.tokens().is_empty() {
                return Ok(HashSet::new());
            }
            let canonical = canonicalize_binding(profile_name, action, binding)?;
            let keys = match canonical {
                KeyBinding::Single(name) => vec![name],
                KeyBinding::List(names) => names,
            };
            keys.into_iter()
                .map(|name| {
                    key_code_from_canonical(&name).ok_or_else(|| {
                        format!("unsupported key name \"{name}\" for action \"{action}\"")
                    })
                })
                .collect()
        };
        let bindings = Self {
            accelerate: set("accelerate")?,
            brake: set("brake")?,
            left: set("left")?,
            right: set("right")?,
            drift: set("drift")?,
            boost: set("boost")?,
            reorder: set("reorder")?,
            instant: set("instant")?,
            reset: set("reset")?,
        };
        let mut claimed = HashMap::<KeyCode, &str>::new();
        for (action, keys) in [
            ("accelerate", &bindings.accelerate),
            ("brake", &bindings.brake),
            ("left", &bindings.left),
            ("right", &bindings.right),
            ("drift", &bindings.drift),
            ("boost", &bindings.boost),
            ("reorder", &bindings.reorder),
            ("instant", &bindings.instant),
            ("reset", &bindings.reset),
        ] {
            for key in keys {
                if let Some(previous) = claimed.insert(*key, action) {
                    return Err(format!(
                        "controls profile \"{profile_name}\" binds key {key:?} to both \"{previous}\" and \"{action}\""
                    ));
                }
            }
        }
        Ok(bindings)
    }
}

fn canonicalize_binding(
    profile: &str,
    action: &str,
    binding: &KeyBinding,
) -> Result<KeyBinding, String> {
    let tokens = binding.tokens();
    if tokens.is_empty() {
        return Err(format!(
            "controls profile \"{profile}\" action \"{action}\" must bind at least one key"
        ));
    }
    let mut keys = Vec::new();
    for token in tokens {
        for canonical in parse_key_token(token)
            .map_err(|err| format!("controls profile \"{profile}\" action \"{action}\": {err}"))?
        {
            if canonical == "Escape" {
                return Err(format!(
                    "controls profile \"{profile}\" action \"{action}\" uses Escape, which is reserved for pause and prompt handling"
                ));
            }
            if !keys.contains(&canonical) {
                keys.push(canonical);
            }
        }
    }
    Ok(KeyBinding::from_canonical(keys))
}

/// Resolve a W3C `KeyboardEvent.code` or human-friendly alias to one or more
/// canonical W3C key names.
pub fn parse_key_token(token: &str) -> Result<Vec<String>, String> {
    let raw = token.trim();
    if raw.is_empty() {
        return Err("key name must not be empty".into());
    }
    let lower = raw.to_ascii_lowercase();
    let aliases: &[&str] = match lower.as_str() {
        "up" | "arrowup" => &["ArrowUp"],
        "down" | "arrowdown" => &["ArrowDown"],
        "left" | "arrowleft" => &["ArrowLeft"],
        "right" | "arrowright" => &["ArrowRight"],
        "space" | "spacebar" => &["Space"],
        "esc" | "escape" => &["Escape"],
        "return" | "enter" => &["Enter"],
        "tab" => &["Tab"],
        "backspace" | "bksp" => &["Backspace"],
        "del" | "delete" => &["Delete"],
        "ins" | "insert" => &["Insert"],
        "pgup" | "pageup" => &["PageUp"],
        "pgdn" | "pagedown" => &["PageDown"],
        "home" => &["Home"],
        "end" => &["End"],
        "shift" => &["ShiftLeft", "ShiftRight"],
        "lshift" | "leftshift" | "shiftleft" => &["ShiftLeft"],
        "rshift" | "rightshift" | "shiftright" => &["ShiftRight"],
        "ctrl" | "control" => &["ControlLeft", "ControlRight"],
        "lctrl" | "leftctrl" | "leftcontrol" | "controlleft" => &["ControlLeft"],
        "rctrl" | "rightctrl" | "rightcontrol" | "controlright" => &["ControlRight"],
        "alt" | "option" => &["AltLeft", "AltRight"],
        "lalt" | "leftalt" | "altleft" => &["AltLeft"],
        "ralt" | "rightalt" | "altgr" | "altright" => &["AltRight"],
        "meta" | "super" | "cmd" | "command" => &["Meta"],
        "lmeta" | "leftmeta" | "superleft" => &["SuperLeft"],
        "rmeta" | "rightmeta" | "superright" => &["SuperRight"],
        "capslock" | "caps" => &["CapsLock"],
        "numlock" => &["NumLock"],
        "printscreen" | "prtsc" => &["PrintScreen"],
        "scrolllock" => &["ScrollLock"],
        "pause" => &["Pause"],
        "minus" | "-" => &["Minus"],
        "equal" | "=" => &["Equal"],
        "comma" | "," => &["Comma"],
        "period" | "." => &["Period"],
        "slash" | "/" => &["Slash"],
        "semicolon" | ";" => &["Semicolon"],
        "quote" | "'" => &["Quote"],
        "backquote" | "`" => &["Backquote"],
        "bracketleft" | "[" => &["BracketLeft"],
        "bracketright" | "]" => &["BracketRight"],
        "backslash" | "\\" => &["Backslash"],
        "plus" => &["Equal"],
        "numpadplus" => &["NumpadAdd"],
        "numpadminus" => &["NumpadSubtract"],
        "numpadmultiply" | "numpadstar" => &["NumpadMultiply"],
        "numpaddivide" => &["NumpadDivide"],
        "numpadenter" => &["NumpadEnter"],
        "numpaddecimal" => &["NumpadDecimal"],
        "numpadcomma" => &["NumpadComma"],
        _ => &[],
    };
    if !aliases.is_empty() {
        return Ok(aliases.iter().map(|name| (*name).to_owned()).collect());
    }
    if raw.len() == 1 {
        let ch = raw.chars().next().unwrap_or_default();
        if ch.is_ascii_alphabetic() {
            return Ok(vec![format!("Key{}", ch.to_ascii_uppercase())]);
        }
        if ch.is_ascii_digit() {
            return Ok(vec![format!("Digit{ch}")]);
        }
    }
    if let Some((name, _)) = KEY_TABLE
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(&lower))
    {
        return Ok(vec![(*name).to_owned()]);
    }
    let suggestions = key_suggestions(&lower);
    let hint = if suggestions.is_empty() {
        "examples: KeyW, ArrowUp, Space, ShiftLeft, ControlRight, Digit1, Escape".to_owned()
    } else {
        format!(
            "did you mean {}? examples: KeyW, ArrowUp, Space, ShiftLeft, ControlRight, Digit1, Escape",
            suggestions
                .iter()
                .map(|value| format!("\"{value}\""))
                .collect::<Vec<_>>()
                .join(" or ")
        )
    };
    Err(format!("invalid key name \"{raw}\"; {hint}"))
}

pub fn key_code_from_canonical(name: &str) -> Option<KeyCode> {
    KEY_TABLE
        .iter()
        .find(|(canonical, _)| canonical.eq_ignore_ascii_case(name.trim()))
        .map(|(_, code)| *code)
}

fn key_suggestions(lower: &str) -> Vec<String> {
    let mut candidates: Vec<(usize, String)> = KEY_TABLE
        .iter()
        .map(|(name, _)| {
            (
                levenshtein(lower, &name.to_ascii_lowercase()),
                (*name).to_owned(),
            )
        })
        .chain(
            [
                ("up", "ArrowUp"),
                ("down", "ArrowDown"),
                ("left", "ArrowLeft"),
                ("right", "ArrowRight"),
                ("space", "Space"),
                ("esc", "Escape"),
                ("lshift", "ShiftLeft"),
                ("rshift", "ShiftRight"),
                ("lctrl", "ControlLeft"),
                ("rctrl", "ControlRight"),
                ("shift", "ShiftLeft"),
                ("ctrl", "ControlLeft"),
                ("alt", "AltLeft"),
            ]
            .into_iter()
            .map(|(alias, canonical)| (levenshtein(lower, alias), canonical.to_owned())),
        )
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut out: Vec<String> = Vec::new();
    for (distance, name) in candidates {
        if distance > 3 || out.contains(&name) {
            continue;
        }
        out.push(name);
        if out.len() == 3 {
            break;
        }
    }
    out
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.iter().enumerate() {
        let mut current = vec![i + 1; b.len() + 1];
        for (j, right) in b.iter().enumerate() {
            let cost = usize::from(left != right);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        previous = current;
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(entries: &[(&str, KeyBinding)]) -> RawControlProfile {
        let mut raw = RawControlProfile::default();
        for (action, binding) in entries {
            assert!(raw.set(action, binding.clone()));
        }
        raw
    }

    fn single(value: &str) -> KeyBinding {
        KeyBinding::Single(value.into())
    }

    fn list(values: &[&str]) -> KeyBinding {
        KeyBinding::List(values.iter().map(|value| (*value).to_owned()).collect())
    }

    #[test]
    fn parses_w3c_codes_and_short_aliases_case_insensitively() {
        assert_eq!(parse_key_token("KeyW").unwrap(), vec!["KeyW"]);
        assert_eq!(parse_key_token("keyw").unwrap(), vec!["KeyW"]);
        assert_eq!(parse_key_token("w").unwrap(), vec!["KeyW"]);
        assert_eq!(parse_key_token("W").unwrap(), vec!["KeyW"]);
        assert_eq!(parse_key_token("Digit1").unwrap(), vec!["Digit1"]);
        assert_eq!(parse_key_token("1").unwrap(), vec!["Digit1"]);
        assert_eq!(parse_key_token("Up").unwrap(), vec!["ArrowUp"]);
        assert_eq!(parse_key_token("arrowdown").unwrap(), vec!["ArrowDown"]);
        assert_eq!(parse_key_token("Space").unwrap(), vec!["Space"]);
        assert_eq!(parse_key_token("space").unwrap(), vec!["Space"]);
        assert_eq!(parse_key_token("Esc").unwrap(), vec!["Escape"]);
        assert_eq!(parse_key_token("LShift").unwrap(), vec!["ShiftLeft"]);
        assert_eq!(parse_key_token("RShift").unwrap(), vec!["ShiftRight"]);
        assert_eq!(parse_key_token("LCtrl").unwrap(), vec!["ControlLeft"]);
        assert_eq!(parse_key_token("RCtrl").unwrap(), vec!["ControlRight"]);
        assert_eq!(
            parse_key_token("Shift").unwrap(),
            vec!["ShiftLeft", "ShiftRight"]
        );
        assert_eq!(
            parse_key_token("Ctrl").unwrap(),
            vec!["ControlLeft", "ControlRight"]
        );
        assert_eq!(parse_key_token("Alt").unwrap(), vec!["AltLeft", "AltRight"]);
        assert_eq!(parse_key_token("F12").unwrap(), vec!["F12"]);
        assert_eq!(parse_key_token("Numpad5").unwrap(), vec!["Numpad5"]);
        assert_eq!(parse_key_token("KeyW").unwrap().len(), 1);
        assert_eq!(key_code_from_canonical("KeyW"), Some(KeyCode::KeyW));
        assert_eq!(
            key_code_from_canonical("ControlRight"),
            Some(KeyCode::ControlRight)
        );
    }

    #[test]
    fn invalid_key_names_report_suggestions_and_examples() {
        let error = parse_key_token("ShftLeft").unwrap_err();
        assert!(error.contains("ShftLeft"), "{error}");
        assert!(error.contains("ShiftLeft"), "{error}");
        let error = parse_key_token("NotAKey").unwrap_err();
        assert!(error.contains("examples: KeyW"), "{error}");
    }

    #[test]
    fn builtin_default_and_wasd_profiles_match_the_documented_bindings() {
        let resolved = ResolvedControls::builtin();
        assert_eq!(resolved.active, "default");
        let default = resolved.profiles.get("default").unwrap();
        assert_eq!(default.accelerate, list(&["ArrowUp", "KeyO"]));
        assert_eq!(default.brake, list(&["ArrowDown", "KeyL"]));
        assert_eq!(default.left, list(&["ArrowLeft", "KeyK"]));
        assert_eq!(default.right, list(&["ArrowRight", "Semicolon"]));
        assert_eq!(default.drift, list(&["ShiftLeft", "ShiftRight", "KeyW"]));
        assert_eq!(
            default.boost,
            list(&["ControlLeft", "ControlRight", "KeyA"])
        );
        assert_eq!(default.reorder, list(&["AltRight", "KeyS"]));
        assert_eq!(default.instant, list(&["Space", "KeyX"]));
        assert_eq!(default.reset, single("KeyR"));
        let wasd = resolved.profiles.get("wasd").unwrap();
        assert_eq!(wasd.accelerate, single("KeyW"));
        assert_eq!(wasd.brake, single("KeyS"));
        assert_eq!(wasd.left, single("KeyA"));
        assert_eq!(wasd.right, single("KeyD"));
        assert_eq!(wasd.drift, list(&["ShiftLeft", "ShiftRight"]));
        assert_eq!(wasd.boost, single("Space"));
        assert_eq!(wasd.reorder, single("AltRight"));
        assert_eq!(wasd.instant, single("KeyX"));
        assert_eq!(wasd.reset, single("KeyR"));
    }

    #[test]
    fn arbitrary_number_of_profiles_merge_builtins_and_expand_aliases() {
        let mut config = ControlsConfig::default();
        config.profiles.insert(
            "default".into(),
            profile(&[("boost", single("LCtrl")), ("drift", single("Shift"))]),
        );
        config.profiles.insert(
            "arrows_plus".into(),
            profile(&[
                ("accelerate", single("W")),
                ("brake", single("S")),
                ("left", single("A")),
                ("right", single("D")),
                ("drift", single("Shift")),
                ("boost", single("Space")),
                ("reorder", single("AltRight")),
                ("instant", single("KeyX")),
                ("reset", single("F1")),
            ]),
        );
        config.profiles.insert(
            "custom_third".into(),
            profile(&[("accelerate", list(&["Up", "KeyI"]))]),
        );
        config.active = "arrows_plus".into();
        let resolved = ResolvedControls::resolve(&config).unwrap();
        assert_eq!(resolved.profiles.len(), 4);
        let default = resolved.profiles.get("default").unwrap();
        assert_eq!(default.boost, single("ControlLeft"));
        assert_eq!(default.drift, list(&["ShiftLeft", "ShiftRight"]));
        assert_eq!(default.accelerate, list(&["ArrowUp", "KeyO"]));
        assert_eq!(default.brake, list(&["ArrowDown", "KeyL"]));
        let custom = resolved.profiles.get("custom_third").unwrap();
        assert_eq!(custom.accelerate, list(&["ArrowUp", "KeyI"]));
        assert_eq!(custom.brake, list(&["ArrowDown", "KeyL"]));
        assert_eq!(resolved.active, "arrows_plus");
        let bindings = resolved.active_bindings().unwrap();
        assert!(bindings.accelerate.contains(&KeyCode::KeyW));
        assert!(bindings.brake.contains(&KeyCode::KeyS));
        assert!(bindings.left.contains(&KeyCode::KeyA));
        assert!(bindings.right.contains(&KeyCode::KeyD));
        assert!(bindings.boost.contains(&KeyCode::Space));
        assert!(bindings.reset.contains(&KeyCode::F1));
        assert!(bindings.drift.contains(&KeyCode::ShiftLeft));
        assert!(bindings.drift.contains(&KeyCode::ShiftRight));
    }

    #[test]
    fn unknown_active_profile_and_unknown_actions_are_rejected() {
        let mut config = ControlsConfig::default();
        config.active = "missing".into();
        let error = ResolvedControls::resolve(&config).unwrap_err();
        assert!(error.contains("unknown profile \"missing\""), "{error}");
        assert!(error.contains("default"), "{error}");
        assert!(error.contains("wasd"), "{error}");

        let error =
            serde_json::from_str::<ControlsConfig>(r#"{"profiles":{"typo":{"accelrate":"W"}}}"#)
                .unwrap_err()
                .to_string();
        assert!(error.contains("accelrate"), "{error}");
    }

    #[test]
    fn legacy_profiles_can_claim_every_new_default_key() {
        let config: ControlsConfig = serde_json::from_str(r#"{
            "profiles": {
                "custom": {"boost": ["W", "O", "L", "K", "Semicolon", "S", "AltRight", "Space", "X"], "drift": ["Shift", "A"]},
                "wasd": {"boost": ["Space", "X", "AltRight"]}
            }
        }"#).unwrap();
        let resolved = ResolvedControls::resolve(&config).unwrap();
        for name in ["custom", "wasd"] {
            let bindings = ControlBindings::from_profile(&resolved.profiles[name]).unwrap();
            assert!(bindings.instant.is_empty());
            assert!(bindings.reorder.is_empty());
            assert!(bindings.boost.contains(&KeyCode::KeyX));
        }
        let custom = ControlBindings::from_profile(&resolved.profiles["custom"]).unwrap();
        assert_eq!(custom.accelerate, HashSet::from([KeyCode::ArrowUp]));
        assert_eq!(custom.brake, HashSet::from([KeyCode::ArrowDown]));
        assert_eq!(custom.left, HashSet::from([KeyCode::ArrowLeft]));
        assert_eq!(custom.right, HashSet::from([KeyCode::ArrowRight]));
        assert!(custom.boost.contains(&KeyCode::KeyW));
        assert!(!custom.drift.contains(&KeyCode::KeyW));
    }

    #[test]
    fn config_file_accepts_single_string_or_list_per_action() {
        let json = r#"{"active":"wasd","profiles":{"wasd":{"accelerate":"W","brake":["S","Down"],"drift":"Shift","boost":"Space","reset":"R"}}}"#;
        let config: ControlsConfig = serde_json::from_str(json).unwrap();
        assert_eq!(config.active, "wasd");
        let resolved = ResolvedControls::resolve(&config).unwrap();
        let wasd = resolved.profiles.get("wasd").unwrap();
        assert_eq!(wasd.accelerate, single("KeyW"));
        assert_eq!(wasd.brake, list(&["KeyS", "ArrowDown"]));
        assert_eq!(wasd.drift, list(&["ShiftLeft", "ShiftRight"]));
    }

    #[test]
    fn control_bindings_resolve_to_winit_key_codes() {
        let resolved = ResolvedControls::builtin();
        let bindings = resolved.active_bindings().unwrap();
        assert!(bindings.accelerate.contains(&KeyCode::ArrowUp));
        assert!(bindings.brake.contains(&KeyCode::ArrowDown));
        assert!(bindings.left.contains(&KeyCode::ArrowLeft));
        assert!(bindings.right.contains(&KeyCode::ArrowRight));
        assert!(bindings.drift.contains(&KeyCode::ShiftLeft));
        assert!(bindings.drift.contains(&KeyCode::ShiftRight));
        assert!(bindings.boost.contains(&KeyCode::ControlLeft));
        assert!(bindings.boost.contains(&KeyCode::ControlRight));
        assert!(bindings.boost.contains(&KeyCode::KeyA));
        assert!(bindings.reorder.contains(&KeyCode::AltRight));
        assert!(bindings.reorder.contains(&KeyCode::KeyS));
        assert!(bindings.instant.contains(&KeyCode::Space));
        assert!(bindings.instant.contains(&KeyCode::KeyX));
        assert!(bindings.reset.contains(&KeyCode::KeyR));
    }

    #[test]
    fn rejects_reserved_escape_and_duplicate_action_keys_in_every_profile() {
        let mut config = ControlsConfig::default();
        config
            .profiles
            .insert("custom".into(), profile(&[("left", single("Escape"))]));
        config.active = "custom".into();
        let error = ResolvedControls::resolve(&config).unwrap_err();
        assert!(error.contains("Escape"), "{error}");
        assert!(error.contains("reserved"), "{error}");

        let mut config = ControlsConfig::default();
        config
            .profiles
            .insert("custom".into(), profile(&[("drift", single("KeyR"))]));
        config.active = "custom".into();
        let error = ResolvedControls::resolve(&config).unwrap_err();
        assert!(error.contains("KeyR"), "{error}");
        assert!(error.contains("reset"), "{error}");
        assert!(error.contains("drift"), "{error}");
    }
}
