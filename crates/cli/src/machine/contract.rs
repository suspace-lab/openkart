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
        "freeRace":{"deprecated":true,"description":"Legacy time trial preferences, migrated to the local cache by play.","type":"object","additionalProperties":false,"required":["track","speed","laps"],
            "properties":{"track":{"type":"string"},"speed":{"type":"string"},"laps":{"type":"integer","minimum":1,"maximum":u32::MAX},"ghost":{"type":"boolean"}}},
        "progress":{"type":"object","additionalProperties":{"type":"object","required":["story","lessons"],"additionalProperties":false,
            "properties":{"story":{"type":"object","required":["passed"],"properties":{"last":{"deprecated":true,"type":["string","null"]},"passed":{"type":"array","items":{"type":"string"}}}},
            "lessons":{"type":"object","required":["exams","school"],"properties":{"exams":{"type":"object"},"school":{"type":"object"},"legacy":{"type":"object"},"license_grade":{"type":["integer","null"]}}}}}},
        "nickname":{"type":"string","description":"Display name, trimmed to at most 128 UTF-8 bytes with no internal control characters. Omitted or blank uses the race default."},
        "kart":{"type":"string"},"character":{"type":"string"},"riderColor":integer(u32::MAX),
        "stockExceed":{"type":"boolean"}}})
}

pub(super) fn patch() -> Value {
    let mut fields = profile(false)["properties"].take();
    let props = fields.as_object_mut().unwrap();
    props.remove("format");
    props.remove("progress");
    props.remove("freeRace");
    let equipment = props.remove("equipment").unwrap();
    for (key, shape) in equipment["properties"].as_object().unwrap() {
        props.insert(format!("equipment.{key}"), shape.clone());
    }
    let keys: Vec<_> = props.keys().cloned().collect();
    json!({"type":"object","required":["schema","set","unset"],"additionalProperties":false,
        "anyOf":[{"properties":{"set":{"minProperties":1}}},{"properties":{"unset":{"minItems":1}}}],
        "properties":{"schema":{"const":"openkart.profile-patch/1"},
        "kartBindings":{"type":"object","description":"Exact legacy garage keys mapped to catalog model IDs. Preserve this field when replaying generated patches.","additionalProperties":{"type":"string","minLength":1}},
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
    for key in openkart_runtime::controls::ACTIONS {
        actions[key] = binding.clone();
    }
    json!({"type":"object","required":["region"],"oneOf":[{"required":["client"]},{"required":["content"]}],"additionalProperties":false,"properties":{
        "content":{"type":"string","minLength":1},"client":{"type":"string","minLength":1},"region":{"type":"string","enum":["auto","cn","kr","tw","en","zz"]},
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
    if path == "content.validate" {
        result["effects"] = json!({"reads":["dir"],"writes":[],"records":"off"});
        result["outputSchemas"] = json!(["openkart.content-report/1"]);
        result["output"] = shape(
            "content-report",
            &[
                "operation",
                "id",
                "version",
                "packageSha256",
                "manifestSha256",
                "files",
                "packlets",
                "tracks",
                "karts",
                "characters",
            ],
            json!({
                "operation":{"const":"validate"},"id":{"type":"string"},"version":{"type":"string"},
                "packageSha256":{"type":"string","pattern":"^[0-9a-f]{64}$"},"manifestSha256":{"type":"null"},
                "files":integer(16384),"packlets":{"const":0},"tracks":integer(16384),"karts":integer(16384),"characters":integer(16384)
            }),
        );
        return;
    }
    if path == "api.render.preview" {
        result["needsPack"] = json!(true);
        result["effects"] =
            json!({"reads":["pack"],"writes":["output"],"records":"off","overwrite":false});
        result["outputSchemas"] = json!(["openkart.render-result/1"]);
        result["output"] = shape(
            "render-result",
            &[
                "kind",
                "id",
                "width",
                "height",
                "view",
                "rendererRevision",
                "backend",
                "warnings",
                "artifact",
            ],
            json!({
                "kind":{"enum":["kart","character","track"]},"view":{"enum":["threeQuarter","topDown"]},
                "width":{"type":"integer","minimum":1,"maximum":4096},"height":{"type":"integer","minimum":1,"maximum":4096},
                "artifact":{"type":"object","required":["path","format","alpha"],"properties":{"format":{"const":"png"}}}
            }),
        );
        result["constraints"] = json!({"size":"WxH","maxDimension":4096,"kartItemIdRequiresKind":"kart","output":"absoluteNewPng","hud":false,"trackSource":"scene"});
        return;
    }
    if path == "schema" {
        result["effects"] = json!({"reads":[],"writes":[]});
        result["outputSchemas"] = json!([
            "openkart.cli/1",
            "openkart.cli-command/1",
            "openkart.protocol/1",
            "openkart.session/1",
            "openkart.drive/1",
            "openkart.control/1",
            "openkart.input/1",
            "openkart.hud/1",
            "openkart.edges/1",
            "openkart.wheels/1",
            "openkart.render-result/1",
            "openkart.preview/1"
        ]);
        return;
    }
    if path.starts_with("api.catalog.") || path == "api.tune.compile" {
        pack_command(path, result);
        return;
    }
    if path.starts_with("api.race.")
        || path.starts_with("api.share.")
        || path.starts_with("api.replay.")
    {
        operation(path, result);
        return;
    }
    let config_file = path.starts_with("api.config.");
    let resource = if config_file { "config" } else { "profile" };
    let read = path.ends_with(".read");
    let create = path.ends_with(".create");
    let mut reads = if create { vec![] } else { vec![resource] };
    if path == "api.config.set-profile" {
        reads.extend(["profile", "garage"]);
        result["exactlyOne"] = json!(["--profile", "--clear"]);
        result["conditionalReads"] = json!({"profile":"--profile","garage":"--profile"});
    } else if !read {
        reads.push("input");
        result["stdin"] = json!({"flag":"--input","value":"-","maxBytes":LIMIT,"terminal":false});
        result["inputFormat"] = json!(if config_file && create {
            "yaml"
        } else {
            "json"
        });
        if path == "api.profile.patch" {
            result["constraints"] = json!([
                "uniqueKeys",
                "disjointSetUnset",
                "explicitSelectorChanges",
                "exclusiveLampAndCoatingVariants",
                "exclusiveStockExceed"
            ]);
        }
        result["input"] = if path == "api.config.patch" {
            result["constraints"] = json!(["uniqueKeys", "disjointSetUnset", "plainBlockMappings"]);
            settings()
        } else if config_file {
            config()
        } else if create {
            profile(false)
        } else {
            patch()
        };
    }
    if !config_file {
        reads.push("garage");
        if read {
            reads.push("config");
            result["conditionalReads"] = json!({"config":"when --profile is omitted"});
        }
    }
    result["effects"] = json!({"reads":reads,"writes":if read {vec![]} else if config_file {vec![resource]} else {vec![resource,"garage"]},"dryRunWrites":[]});
    result["maxFileBytes"] = json!(LIMIT);
    if read {
        let schema = format!("openkart.{resource}-read/1");
        result["outputSchemas"] = json!([schema]);
        result["output"] = json!({"type":"object","required":["schema",resource,"revision"],
            "properties":{"schema":{"const":schema},"revision":{"type":"string"},
                (resource):if config_file {let mut c=config();c.as_object_mut().unwrap().remove("required");c.as_object_mut().unwrap().remove("oneOf");c["additionalProperties"]=json!(true);for k in ["defaults","video","window","audio","controls"]{c["properties"][k]["additionalProperties"]=json!(true)}c} else {profile(true)}}});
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
        result["effects"]["reads"] = json!(["input", "pack", "profile", "garage", "config"]);
        let lookup = "switching karts, unbound profile or explicit --profile or --config";
        result["conditionalReads"] = json!({"profile":lookup,"garage":lookup,
            "config":"without --profile when switching karts, resolving an unbound profile or using --config"});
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
            "changes":{"type":"object","oneOf":[{"required":["resetPerformance"],"maxProperties":1},{"not":{"required":["resetPerformance"]}}],"minProperties":1,"additionalProperties":false,"properties":{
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
        "candidateReason":{"const":"editionSuffixRemoved"},"category":text,"kartItemIds":{"type":"array","items":integer(u16::MAX.into())}}}});
    let mut fields = match name {
        "pack" => json!({"speeds":array,"defaultSpeed":{"type":["string","null"]},
            "defaultEra":{"const":"auto"},
            "eraBySpeed":{"type":"object","additionalProperties":{"enum":openkart_runtime::Era::ALL}},
            "eras":{"type":"array","items":{"type":"string","enum":openkart_runtime::Era::ALL}},
            "modes":array,"counts":{"type":"object","required":["tracks","karts","characters","equipment"]}}),
        "list" => {
            json!({"kind":text,"total":{"type":"integer","minimum":0},"items":items,"nextOffset":{"type":["integer","null"]}})
        }
        "export" => {
            result["maxBytes"] = json!(super::catalog::MAX_BYTES);
            json!({"groups":{"type":"array","items":{"type":"object","required":["kind","items","total"],
                "properties":{"kind":text,"total":{"type":"integer","minimum":0},"items":items}}},"nextCursor":{"type":["string","null"]}})
        }
        "tuning" => {
            json!({"kartId":text,"kartItemId":integer(u16::MAX.into()),"effectiveKartItemId":integer(u16::MAX.into()),
            "grade":{"type":["integer","null"]},"section":{"enum":["tunes","parts","skills","exceed","appearance"]},"data":tuning_data()})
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

pub(super) fn protocol(p: &str) -> Result<Value, super::Failure> {
    if let Some(spec) = crate::session::protocol(p) {
        return Ok(spec);
    }
    if p == openkart_runtime::session::SCHEMA {
        return Ok(
            json!({"schema":"openkart.protocol/1","protocol":p,"definition":crate::session::contract()}),
        );
    }
    if p == "openkart.preview/1" {
        return Ok(crate::session::preview_contract());
    }
    if p == "openkart.race-equipment/1" {
        return Ok(json!({"schema":"openkart.protocol/1","protocol":p,"definition":equipment()}));
    }
    if p == "openkart.profile/1" {
        return Ok(
            json!({"schema":"openkart.protocol/1","protocol":p,"definition":profile(false)}),
        );
    }
    if p == crate::session::SCHEMA {
        return Ok(crate::session::contract());
    }
    if p == "openkart.cli/1" {
        return super::schema(None);
    }
    let index = super::schema(None)?;
    for item in index["commands"].as_array().unwrap() {
        let path = item["path"].as_str().unwrap();
        if !path.starts_with("api.") {
            continue;
        }
        let mut leaf = json!({});
        describe(path, &mut leaf);
        if p == "openkart.error/1" {
            leaf = super::schema(Some(path))?;
        }
        for key in ["input", "output", "error"] {
            let mut body = leaf[key].clone();
            if body["properties"]["schema"]["const"] == p {
                if p == "openkart.file-change/1" {
                    body["properties"]["revision"] = json!({"type":["string","null"]});
                    body["properties"]["validation"] = json!({"enum":["offline","catalog"]})
                }
                return Ok(json!({"schema":"openkart.protocol/1","protocol":p,"definition":body}));
            }
        }
    }
    Err(super::Failure::new(
        3,
        "not_found",
        "Unknown protocol",
        Some("--protocol"),
    ))
}

fn settings() -> Value {
    let c = config();
    let mut fields = json!({});
    for section in ["video", "defaults", "audio"] {
        for (k, v) in c["properties"][section]["properties"].as_object().unwrap() {
            fields[format!("{section}.{k}")] = v.clone()
        }
    }
    fields["controls.active"] = json!({"type":"string"});
    let actions = &c["properties"]["controls"]["properties"]["profiles"]["additionalProperties"]
        ["properties"];
    let pattern = format!(
        r"^controls\.profiles\.[^./\s]+\.({})$",
        actions
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join("|")
    );
    let paths = fields
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    fields["client"] = c["properties"]["client"].clone();
    json!({"type":"object","required":["schema"],"additionalProperties":false,"maxOperations":256,
 "anyOf":[{"required":["set"],"properties":{"set":{"minProperties":1}}},{"required":["unset"],"properties":{"unset":{"minItems":1}}}],
 "properties":{"schema":{"const":"openkart.config-patch/1"},"set":{"type":"object","properties":fields,"additionalProperties":false,"patternProperties":{(pattern.clone()):{"oneOf":[{"type":"string"},{"type":"array","items":{"type":"string"}}]}}},
 "unset":{"type":"array","uniqueItems":true,"items":{"anyOf":[{"enum":paths},{"pattern":pattern,"type":"string"}]}}}})
}
fn tuning_data() -> Value {
    let ability = json!({"type":"array","items":{"type":"object","required":["id","key","title","tiers"],"properties":{"id":integer(65535),"key":{"type":"string"},"title":{"type":["string","null"]},"tiers":{"type":"object","additionalProperties":{"type":"number"}}}}});
    json!({"type":"object","anyOf":[
 {"required":["sockets","fixed","tunes"],"properties":{"sockets":integer(u32::MAX),"fixed":{"type":["string","null"]},"tunes":ability}},
 {"required":["skills","budgets"],"properties":{"skills":ability,"budgets":{"type":"array","items":integer(65535)}}},
 {"required":["stockExceed","exceedTypes","exceedProhibited"],"properties":{"stockExceed":{"type":["integer","null"]},"exceedTypes":{"type":"object","additionalProperties":{"type":"string"}},"exceedProhibited":{"type":"boolean"}}},
 {"additionalProperties":{"type":"object","required":["locked","stock","options"],"properties":{"locked":{"type":"boolean"},"stock":{"type":["integer","null"]},"options":{"type":"array","items":{"type":"object","required":["id","title","rarity","tier","value"]}}}}},
 {"additionalProperties":{"type":"array","items":{"type":"object","required":["id","name"]}}}]})
}
fn shape(name: &str, required: &[&str], mut props: Value) -> Value {
    props["schema"] = json!({"const":format!("openkart.{name}/1")});
    let mut keys = vec!["schema"];
    keys.extend_from_slice(required);
    json!({"type":"object","required":keys,"properties":props})
}
fn operation(path: &str, result: &mut Value) {
    let text = json!({"type":"string","minLength":1});
    let mut spec = shape(
        "race-spec",
        &["trackId", "kartId", "characterId"],
        json!({"trackId":text,"kartId":text,"characterId":text,"kartItemId":{"type":["integer","null"],"minimum":0,"maximum":65535},"profile":profile(false),"speed":text,"mode":{"enum":crate::RaceMode::SUPPORTED},"era":{"enum":openkart_runtime::Era::ALL},"laps":{"type":"integer","minimum":1,"maximum":u32::MAX},"ghost":{"const":"off"}}),
    );
    spec["additionalProperties"] = json!(false);
    let plan = shape(
        "race-plan",
        &[
            "requested",
            "resolved",
            "sources",
            "dependencies",
            "warnings",
            "eligibility",
            "catalogRevision",
            "selectionRevision",
            "rulesRevision",
            "planRevision",
            "scope",
        ],
        json!({"requested":spec,"resolved":{"type":"object","required":["trackId","kartId","characterId","region","laps","speed","selectedEra","effectiveEra","stockSource"]},"sources":{"type":"object"},"dependencies":{"type":"array"},"warnings":{"type":"array"},"eligibility":{"type":"object"},"catalogRevision":text,"selectionRevision":text,"rulesRevision":text,"planRevision":text,"scope":text}),
    );
    let share = shape(
        "share",
        &["token"],
        json!({"token":{"type":"string","maxLength":65536},"omitted":{"type":"array"}}),
    );
    let race = path.starts_with("api.race.");
    let replay = path.starts_with("api.replay.");
    result["needsPack"] = json!(race);
    result["effects"] = json!({"reads":if race{vec!["pack","input"]}else if replay{vec!["file"]}else{vec!["input"]},"writes":if path.ends_with(".capture"){vec!["screenshot"]}else{vec![]},"records":"off"});
    if replay {
        use openkart_runtime::host::ghost::*;
        result["maxFileBytes"] = json!(MAX_KSV_FILE_BYTES);
        result["maxDecodedBytes"] = json!(MAX_KSV_DECODED_BYTES);
        result["maxSamples"] = json!(MAX_KSV_SAMPLES)
    } else {
        result["stdin"] = json!({"flag":"--input","value":"-","maxBytes":LIMIT,"terminal":false});
        result["inputFormat"] = json!("json");
        result["input"] = match path {
            "api.race.plan" => spec.clone(),
            "api.share.decode" => share.clone(),
            _ => plan.clone(),
        }
    }
    let out = match path {
        "api.share.encode" => share,
        "api.share.decode" => spec,
        "api.race.plan" => plan,
        "api.replay.inspect" => shape(
            "replay-inspect",
            &["version", "durationMs", "timeOffsetMs", "sources", "riders"],
            json!({"riders":{"type":"array","maxItems":8,"items":{"required":["index","durationMs","samples"]}}}),
        ),
        "api.replay.sample" => shape(
            "replay-sample",
            &[
                "version",
                "durationMs",
                "timeOffsetMs",
                "sources",
                "rider",
                "atMs",
                "pose",
            ],
            json!({"pose":{"type":"object","required":["position","basis","velocity","speedKmh","status","visible"]}}),
        ),
        _ => shape(
            "race-result",
            &[
                "planRevision",
                "outcome",
                "episode",
                "episodeAdvances",
                "hostCalls",
                "elapsedMs",
                "finishMs",
                "records",
                "warnings",
                "artifact",
            ],
            json!({"outcome":{"enum":["finished","tickLimit","quit","captured"]},"records":{"const":"off"},"artifact":{"type":["string","null"]}}),
        ),
    };
    result["outputSchemas"] = json!([out["properties"]["schema"]["const"]]);
    result["output"] = out;
}
