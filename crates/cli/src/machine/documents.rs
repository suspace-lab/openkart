//! Offline validation. Selection against a particular pack belongs to preflight.
use super::Failure;
use crate::{
    config::{ConfigFile, ResolvedConfig},
    profile::profile_nickname,
    Profile,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) fn invalid(field: &'static str) -> Failure {
    Failure::new(
        4,
        "invalid_document",
        "Invalid or conflicting document fields",
        Some(field),
    )
}

// Mapping rejects duplicates recursively, including inside dynamically keyed
// objects. Deserialize through the JSON parser so YAML syntax is never accepted
// for a patch or profile.
pub(super) fn strict_json<T: DeserializeOwned>(
    bytes: &[u8],
    field: &'static str,
) -> Result<T, Failure> {
    serde_json::from_slice::<serde_yaml::Mapping>(bytes).map_err(|_| invalid(field))?;
    serde_json::from_slice(bytes).map_err(|_| invalid(field))
}

// Serde also accepts positional sequences for structs. On the wire, an
// object must stay an object, including inside nested equipment selections.
fn same_containers(input: &Value, typed: &Value) -> bool {
    match input {
        Value::Array(items) => typed.as_array().is_some_and(|out| {
            items.len() == out.len() && items.iter().zip(out).all(|(a, b)| same_containers(a, b))
        }),
        Value::Object(fields) => {
            typed.is_object()
                && fields
                    .iter()
                    .all(|(k, v)| typed.get(k).is_none_or(|out| same_containers(v, out)))
        }
        _ => true,
    }
}

pub(super) fn config(bytes: &[u8], path: &Path, create: bool) -> Result<Value, Failure> {
    let field = if create { "--input" } else { "--config" };
    let raw: serde_yaml::Value = serde_yaml::from_slice(bytes).map_err(|_| invalid(field))?;
    if !raw.is_mapping() {
        return Err(invalid(field));
    }
    // Retain only what was supplied. Never serialize ConfigFile defaults.
    let value = serde_json::to_value(raw).map_err(|_| invalid(field))?;
    let file: ConfigFile = serde_json::from_value(value.clone()).map_err(|_| invalid(field))?;
    if create {
        if !same_containers(&value, &json!(file))
            || serde_yaml::from_slice::<ConfigFile>(bytes).map_err(|_| invalid(field))? != file
        {
            return Err(invalid(field));
        }
        if file
            .client
            .as_ref()
            .xor(file.content.as_ref())
            .is_none_or(|p| p.as_os_str().is_empty())
            || !value["region"].is_string()
        {
            return Err(invalid(field));
        }
        // Some legacy config sections ignore unknown keys. Use the public
        // property lists to reject misspelled settings for a new file.
        let schema = super::contract::config();
        let props = &schema["properties"];
        for key in ["", "defaults", "video", "window", "audio", "controls"] {
            let (section, allowed) = if key.is_empty() {
                (&value, props)
            } else {
                (&value[key], &props[key]["properties"])
            };
            if section
                .as_object()
                .is_some_and(|o| o.keys().any(|k| allowed.get(k).is_none()))
            {
                return Err(invalid(field));
            }
        }
        // This validates ranges, controls and option names entirely in memory.
        ResolvedConfig::from_file(path, Some(&file)).map_err(|_| invalid(field))?;
    }
    Ok(value)
}

/// Check the original JSON before positional structs can be reserialized as objects.
pub(crate) fn typed_object<T: DeserializeOwned + Serialize>(
    bytes: &[u8],
    field: &'static str,
) -> Result<T, Failure> {
    let raw: Value = strict_json(bytes, field)?;
    let typed: T = serde_json::from_value(raw.clone()).map_err(|_| invalid(field))?;
    if !same_containers(&raw, &json!(typed)) {
        return Err(invalid(field));
    }
    Ok(typed)
}

pub(super) fn profile(bytes: &[u8], field: &'static str) -> Result<Profile, Failure> {
    let mut p = typed_object(bytes, field)?;
    validate(&mut p, field)?;
    Ok(p)
}

fn validate(p: &mut Profile, field: &'static str) -> Result<(), Failure> {
    p.nickname = profile_nickname(p.nickname.as_deref()).map_err(|_| invalid(field))?;
    let e = &p.equipment;
    if (p.stock_exceed && e.exceed.is_some())
        || (e.parts_tail_lamp_id.is_some() && e.parts_tail_lamp12_id.is_some())
        || [
            e.parts_coating_id.is_some(),
            e.parts_coating12_id.is_some(),
            e.classic_coating_slot.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count()
            > 1
    {
        return Err(invalid(field));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfilePatch {
    schema: String,
    #[serde(default, rename = "kartBindings")]
    bindings: BTreeMap<String, String>,
    set: BTreeMap<String, Value>,
    unset: Vec<String>,
}

// One operation replaces one complete selector or equipment field. Serde
// validates its exact type (including the nested structs and integer widths).
fn slot<'a>(doc: &'a mut Value, key: &str) -> Result<&'a mut Value, Failure> {
    match key {
        "nickname" | "kart" | "character" | "riderColor" | "stockExceed" => Ok(&mut doc[key]),
        _ => match key.strip_prefix("equipment.") {
            // The legacy alias is accepted on profile reads only.
            Some(name) if name != "kartId" && !name.contains('.') => {
                Ok(&mut doc["equipment"][name])
            }
            _ => Err(invalid("--input")),
        },
    }
}

#[cfg(test)]
pub(super) fn apply(before: &Profile, bytes: &[u8]) -> Result<(Profile, Vec<Value>), Failure> {
    apply_selected(before, bytes, None)
}

pub(super) fn apply_selected(
    before: &Profile,
    bytes: &[u8],
    garage: Option<&super::cars::Snapshot>,
) -> Result<(Profile, Vec<Value>), Failure> {
    let patch: ProfilePatch = strict_json(bytes, "--input")?;
    apply_patch(before, patch, garage)
}

pub(super) fn replay(
    mut before: Profile,
    bytes: &[u8],
    garage: &mut super::cars::Snapshot,
) -> Result<(Profile, Vec<Value>), Failure> {
    let patch: ProfilePatch = strict_json(bytes, "--input")?;
    garage.replay_bindings(
        &mut before,
        patch.set.get("kart").and_then(Value::as_str),
        &patch.bindings,
    )?;
    apply_patch(&before, patch, Some(garage))
}

fn apply_patch(
    before: &Profile,
    patch: ProfilePatch,
    garage: Option<&super::cars::Snapshot>,
) -> Result<(Profile, Vec<Value>), Failure> {
    let bad = || invalid("--input");
    if patch.schema != "openkart.profile-patch/1"
        || (patch.set.is_empty() && patch.unset.is_empty())
        || patch.set.values().any(Value::is_null)
    {
        return Err(bad());
    }
    let mut keys = BTreeSet::new();
    let mut doc = json!(before);
    let mut baseline = None;
    if let Some(garage) = garage {
        let model = patch
            .set
            .get("kart")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                before
                    .kart
                    .clone()
                    .filter(|_| !patch.unset.iter().any(|k| k == "kart"))
            });
        let row = patch
            .set
            .get("equipment.kartItemId")
            .and_then(Value::as_u64)
            .and_then(|v| u16::try_from(v).ok());
        if model != before.kart
            || model.is_none() && row.is_some() && row != before.equipment.kart_item_id
        {
            doc = json!(garage.select(before, model, row)?);
            // Report edits against the parked build, but show the actual selector switch.
            let mut destination = doc.clone();
            destination["kart"] = json!(before.kart);
            destination["equipment"]["kartItemId"] = json!(before.equipment.kart_item_id);
            baseline = Some(destination);
        }
    }
    for (key, value) in patch
        .set
        .iter()
        .map(|(k, v)| (k, v.clone()))
        .chain(patch.unset.iter().map(|k| {
            (
                k,
                if k == "stockExceed" {
                    json!(false)
                } else {
                    Value::Null
                },
            )
        }))
    {
        if !keys.insert(key.as_str()) {
            return Err(bad());
        }
        // Null still passes through deny_unknown_fields for deletes.
        *slot(&mut doc, key)? = value;
    }
    let mut after: Profile = serde_json::from_value(doc).map_err(|_| bad())?;
    validate(&mut after, "--input")?;
    // A garage switch already selects the destination row. Other selector changes must
    // explicitly address any previously pinned row, and vice versa.
    for (a, b, selected, changed) in [
        (
            "kart",
            "equipment.kartItemId",
            garage.is_none() && before.equipment.kart_item_id.is_some(),
            before.kart != after.kart,
        ),
        (
            "equipment.kartItemId",
            "kart",
            before.kart.is_some(),
            before.equipment.kart_item_id != after.equipment.kart_item_id,
        ),
        (
            "character",
            "equipment.characterId",
            before.equipment.character_id.is_some(),
            before.character != after.character,
        ),
        (
            "equipment.characterId",
            "character",
            before.character.is_some(),
            before.equipment.character_id != after.equipment.character_id,
        ),
    ] {
        if changed && selected && patch.set.contains_key(a) && !keys.contains(b) {
            return Err(bad());
        }
    }
    let (mut old, mut new) = (baseline.unwrap_or_else(|| json!(before)), json!(after));
    let mut changes = Vec::new();
    for key in keys {
        let from = slot(&mut old, key)?;
        let to = slot(&mut new, key)?;
        if patch.set.get(key).is_some_and(|v| !same_containers(v, to)) {
            return Err(bad());
        }
        if from != to {
            changes.push(json!({"path":key,"before":from,"after":to}));
        }
    }
    Ok((after, changes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nickname_uses_the_same_rules_on_read_and_patch() {
        let read = |nickname: Value| {
            let doc = json!({"format":"openkart.profile/1","nickname":nickname});
            profile(doc.to_string().as_bytes(), "--profile")
        };
        let set = |before: &Profile, nickname: Value| {
            let doc =
                json!({"schema":"openkart.profile-patch/1","set":{"nickname":nickname},"unset":[]});
            apply(before, doc.to_string().as_bytes())
        };

        let default = Profile::default();
        let (named, changes) = set(&default, json!("  青柠 racer  ")).unwrap();
        assert_eq!(named, read(json!("  青柠 racer  ")).unwrap());
        assert_eq!(named.nickname.as_deref(), Some("青柠 racer"));
        assert_eq!(
            changes,
            [json!({"path":"nickname","before":null,"after":"青柠 racer"})]
        );

        let (cleared, changes) = set(&named, json!("  ")).unwrap();
        assert_eq!(cleared, read(json!("  ")).unwrap());
        assert_eq!(cleared, default);
        assert_eq!(
            changes,
            [json!({"path":"nickname","before":"青柠 racer","after":null})]
        );
        let unset = br#"{"schema":"openkart.profile-patch/1","set":{},"unset":["nickname"]}"#;
        assert_eq!(apply(&named, unset).unwrap(), (cleared, changes));

        for bad in [json!("A\nB"), json!("界".repeat(43)), json!(42)] {
            assert!(read(bad.clone()).is_err());
            assert!(set(&named, bad).is_err());
        }
    }
}
