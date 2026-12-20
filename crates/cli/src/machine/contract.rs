//! Machine-only document shapes. Resource values never enter discovery.
use super::files::LIMIT;
use serde_json::{json, Value};

fn integer(max: u32) -> Value {
    json!({"type":"integer","minimum":0,"maximum":max})
}

fn equipment() -> Value {
    let byte = integer(u8::MAX.into());
    let id = integer(u16::MAX.into());
    let item = json!({"oneOf":[id,{"type":"string"}]});
    let skill = json!({"type":"object","required":["id","points"],"additionalProperties":false,
        "properties":{"id":byte,"points":byte}});
    let part = json!({"type":"object","required":["family","slot","itemId","value","grade"],
        "additionalProperties":false,"properties":{"family":{"type":"string"},"slot":{"type":"string"},
        "itemId":id,"value":id,"grade":byte}});
    let parts = |value: &Value| {
        let slot = json!({"anyOf":[value,{"type":"null"}]});
        json!({"type":"object","additionalProperties":false,
            "properties":{"engine":slot,"handle":slot,"wheel":slot,"booster":slot}})
    };
    let mut fields = json!({
        "kartItemId":id,
        "factoryAbilities":{"type":"array","items":id},
        "classicCoatingSlot":byte,
        "classicProgression":{"type":"object","required":["level","points"],"additionalProperties":false,
            "properties":{"level":byte,"points":{"type":"array","minItems":4,"maxItems":4,"items":byte}}},
        "xunProgression":{"type":"object","required":["level","skills","research"],"additionalProperties":false,
            "properties":{"level":byte,"research":byte,"skills":{"type":"array","minItems":3,"maxItems":3,"items":skill}}},
        "xV1Parts":parts(&part),"xunParts":parts(&item),"plantParts":parts(&item),
        "exceed":{"type":"object","required":["upgradeLevel","change"],"additionalProperties":false,
            "properties":{"upgradeLevel":byte,"change":{"type":"object","required":["typeId","fields"],
                "additionalProperties":false,"properties":{"typeId":byte,"fields":{"type":"object"}}}}}
    });
    for key in [
        "characterId",
        "petId",
        "flyingPetId",
        "colorId",
        "plateId",
        "decalId",
        "uniformId",
        "goggleId",
        "headBandId",
        "headPhoneId",
        "handGearLId",
        "balloonId",
        "auraId",
        "ridColorId",
        "specialKitId",
        "rpLucciBonusId",
        "skidMarkId",
        "partsBoosterEffect12Id",
        "partsTailLampId",
        "partsTailLamp12Id",
        "partsCoatingId",
        "partsCoating12Id",
    ] {
        fields[key] = item.clone();
    }
    json!({"type":"object","additionalProperties":false,"properties":fields})
}

fn profile(output: bool) -> Value {
    let mut required = vec!["format"];
    if output {
        required.push("equipment");
    }
    json!({"type":"object","required":required,"additionalProperties":false,"properties":{
        "format":{"const":"openkart.profile/1"},"equipment":equipment(),
        "kart":{"type":"string"},"character":{"type":"string"},"riderColor":integer(u32::MAX),
        "stockExceed":{"type":"boolean"}}})
}

pub(super) fn patch() -> Value {
    let mut fields = profile(false)["properties"].take();
    let props = fields.as_object_mut().unwrap();
    props.remove("format");
    let equipment = props.remove("equipment").unwrap();
    for (key, shape) in equipment["properties"].as_object().unwrap() {
        props.insert(format!("equipment.{key}"), shape.clone());
    }
    let keys: Vec<_> = props.keys().cloned().collect();
    json!({"type":"object","required":["schema","set","unset"],"additionalProperties":false,
        "anyOf":[{"properties":{"set":{"minProperties":1}}},{"properties":{"unset":{"minItems":1}}}],
        "properties":{"schema":{"const":"openkart.profile-patch/1"},
        "set":{"type":"object","additionalProperties":false,"properties":fields},
        "unset":{"type":"array","uniqueItems":true,"items":{"enum":keys}}}})
}

pub(super) fn config() -> Value {
    let text = json!({"type":"string"});
    let flag = json!({"type":"boolean"});
    let volume = json!({"type":"number","minimum":0,"maximum":1});
    let size = json!({"type":"integer","minimum":1,"maximum":crate::config::MAX_WINDOW_SIZE});
    let binding = json!({"oneOf":[text,{"type":"array","items":text},{"type":"null"}]});
    let mut actions = json!({});
    for key in [
        "accelerate",
        "brake",
        "left",
        "right",
        "drift",
        "boost",
        "reorder",
        "instant",
        "reset",
    ] {
        actions[key] = binding.clone();
    }
    json!({"type":"object","required":["client","region"],"additionalProperties":false,"properties":{
        "client":{"type":"string","minLength":1},"region":{"type":"string","enum":["auto","cn","kr","tw","en","zz"]},
        "profile":{"type":["string","null"]},
        "defaults":{"type":"object","additionalProperties":false,"properties":{
            "track":text,"kart":text,"character":text,"speed":text,"mode":text,"ghost":text}},
        "loadout":{"type":["object","null"],"additionalProperties":false,"properties":{
            "default":equipment(),"byKart":{"type":"object","additionalProperties":equipment()}}},
        "video":{"type":["object","null"],"additionalProperties":false,"properties":{
            "width":size,"height":size,"fullscreen":flag,"antialiasing":text,
            "boost_blur":flag,"adaptive_fov":flag,"z7_head_effect":flag,"display_filter":text}},
        "window":{"type":["object","null"],"additionalProperties":false,"properties":{"width":size,"height":size}},
        "audio":{"type":"object","additionalProperties":false,"properties":{
            "bgm_enabled":flag,"bgm_volume":volume,"fx_enabled":flag,"fx_volume":volume,"road_sound":flag}},
        "controls":{"type":"object","additionalProperties":false,"properties":{
            "active":text,"profiles":{"type":"object","additionalProperties":{
                "type":"object","additionalProperties":false,"properties":actions}}}}
    }})
}

pub(super) fn describe(path: &str, result: &mut Value) {
    if path == "schema" {
        result["effects"] = json!({"reads":[],"writes":[]});
        result["outputSchemas"] = json!(["openkart.cli/1", "openkart.cli-command/1"]);
        return;
    }
    if path.starts_with("api.catalog.") || path == "api.tune.compile" {
        pack_command(path, result);
        return;
    }
    let config_file = path.starts_with("api.config.");
    let resource = if config_file { "config" } else { "profile" };
    let read = path.ends_with(".read");
    let create = path.ends_with(".create");
    let mut reads = if create { vec![] } else { vec![resource] };
    if path == "api.config.set-profile" {
        reads.push("profile");
        result["exactlyOne"] = json!(["--profile", "--clear"]);
        result["conditionalReads"] = json!({"profile":"--profile"});
    } else if !read {
        reads.push("input");
        result["stdin"] = json!({"flag":"--input","value":"-","maxBytes":LIMIT,"terminal":false});
        result["inputFormat"] = json!(if config_file { "yaml" } else { "json" });
        if path == "api.profile.patch" {
            result["constraints"] = json!([
                "uniqueKeys",
                "disjointSetUnset",
                "explicitSelectorChanges",
                "exclusiveLampAndCoatingVariants",
                "exclusiveStockExceed"
            ]);
        }
        result["input"] = if config_file {
            config()
        } else if create {
            profile(false)
        } else {
            patch()
        };
    }
    result["effects"] =
        json!({"reads":reads,"writes":if read {vec![]} else {vec![resource]},"dryRunWrites":[]});
    result["maxFileBytes"] = json!(LIMIT);
    if read {
        let schema = format!("openkart.{resource}-read/1");
        result["outputSchemas"] = json!([schema]);
        result["output"] = json!({"type":"object","required":["schema",resource,"revision"],
            "properties":{"schema":{"const":schema},"revision":{"type":"string"},
                (resource):if config_file {json!({"type":"object"})} else {profile(true)}}});
    } else {
        result["absoluteTarget"] = json!(format!("--{resource}"));
        result["outputSchemas"] = json!(["openkart.file-change/1"]);
        result["output"] = json!({"type":"object","required":["schema","target","revision","resultRevision",
            "changes","validation","changed","committed"],"properties":{
            "schema":{"const":"openkart.file-change/1"},"target":{"type":"string"},
            "revision":if create {json!({"type":"null"})} else {json!({"type":"string"})},
            "resultRevision":{"type":"string"},"changes":{"type":"array","items":{"type":"object",
                "required":["path","before","after"],"properties":{"path":{"type":"string"},"before":{},"after":{}}}},
            "validation":{"const":"offline"},"changed":{"type":"boolean"},"committed":{"type":"boolean"}}});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{machine::documents, Profile};

    #[test]
    fn every_published_patch_path_can_be_unset_on_a_partial_profile() {
        let shape = patch();
        let paths = &shape["properties"]["unset"]["items"]["enum"];
        let doc = json!({"schema":"openkart.profile-patch/1","set":{},"unset":paths});
        let (_, changes) = documents::apply(&Profile::default(), doc.to_string().as_bytes())
            .unwrap_or_else(|_| panic!("patch path differs from profile wire spelling"));
        assert!(changes.is_empty());
    }
}

fn pack_command(path: &str, result: &mut Value) {
    result["needsPack"] = json!(true);
    result["effects"] = json!({"reads":["pack"],"writes":[],"dryRunWrites":[]});
    if path == "api.tune.compile" {
        result["effects"]["reads"] = json!(["input", "pack"]);
        result["stdin"] = json!({"flag":"--input","value":"-","maxBytes":LIMIT,"terminal":false});
        result["inputFormat"] = json!("json");
        let id = integer(u16::MAX.into());
        let byte = integer(u8::MAX.into());
        let selection = |key: &str| {
            json!({"type":"array","items":{"type":"object","additionalProperties":false,
            "required":["id",key],"properties":{"id":id,(key):id}}})
        };
        result["input"] = json!({"type":"object","additionalProperties":false,
        "required":["schema","profile","kartId","kartItemId","changes"],"properties":{
            "schema":{"const":"openkart.tune-compile/1"},"profile":profile(false),"kartId":{"type":"string"},"kartItemId":id,
            "changes":{"type":"object","minProperties":1,"additionalProperties":false,"properties":{
                "resetPerformance":{"const":true},"tunes":selection("tier"),"skills":selection("points"),
                "level":byte,"research":byte,"exceed":{"const":"stock"},
                "parts":{"type":"object","minProperties":1,"additionalProperties":false,"properties":{
                    "engine":id,"handle":id,"wheel":id,"booster":id}}
            }}
        }});
        result["outputSchemas"] = json!(["openkart.profile-patch/1"]);
        result["output"] = patch();
        return;
    }
    let name = path.strip_prefix("api.catalog.").unwrap();
    let schema = format!("openkart.catalog-{name}/1");
    let text = json!({"type":"string"});
    let array = json!({"type":"array","items":text});
    let items = json!({"type":"array","items":{"type":"object","required":["id","name","match"],
        "properties":{"id":text,"name":{"type":["string","null"]},"match":{"enum":[null,"exactId","exactName","full","contains","ordered"]},
        "category":text,"kartItemIds":{"type":"array","items":integer(u16::MAX.into())}}}});
    let mut fields = match name {
        "pack" => json!({"speeds":array,"defaultSpeed":{"type":["string","null"]},
            "defaultEra":{"const":"auto"},
            "eraBySpeed":{"type":"object","additionalProperties":{"enum":openkart_runtime::Era::ALL}},
            "acceptedAliases":{"const":openkart_runtime::Era::ALIASES.into_iter().collect::<std::collections::BTreeMap<_,_>>()},
            "eras":{"type":"array","items":{"type":"string","enum":openkart_runtime::Era::ALL}},
            "modes":array,"counts":{"type":"object","required":["tracks","karts","characters","equipment"]}}),
        "list" => json!({"kind":text,"items":items,"nextOffset":{"type":["integer","null"]}}),
        "export" => {
            result["maxBytes"] = json!(super::catalog::MAX_BYTES);
            json!({"groups":{"type":"array","items":{"type":"object","required":["kind","items"],
                "properties":{"kind":text,"items":items}}},"nextCursor":{"type":["string","null"]}})
        }
        "tuning" => {
            json!({"kartId":text,"kartItemId":integer(u16::MAX.into()),"effectiveKartItemId":integer(u16::MAX.into()),
            "grade":{"type":["integer","null"]},"section":text,"data":{"type":"object"}})
        }
        _ => unreachable!(),
    };
    if matches!(name, "list" | "export") {
        result["constraints"] = json!(["categoryExactlyForEquipment", "distinctKinds"]);
    }
    fields["warnings"] = json!({"type":"array","items":{"type":"object"}});
    fields["schema"] = json!({"const":schema});
    fields["region"] = text.clone();
    fields["catalogRevision"] = text;
    let required = fields.as_object().unwrap().keys().collect::<Vec<_>>();
    result["outputSchemas"] = json!([schema]);
    result["output"] = json!({"type":"object","required":required,"properties":fields});
}
