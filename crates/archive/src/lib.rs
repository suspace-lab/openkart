//! Read-only archive decoding and resource namespace ownership. No platform imports.
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    io::Write,
};
mod command;
mod compression;
mod lookup;
mod mounts;
mod rho;
mod rho5;
use command::{decode, dispatch, Owner};
use compression::InflateState;
pub use compression::{deflate, inflate};
use lookup::{Lookup, LookupEntry};
use mounts::*;
use rho::*;
pub use rho::{checksum, xor};
use rho5::*;
mod library;
use library as application_library;
pub mod krdata;
mod rho_table;
pub mod vfs;
pub type Result<T> = std::result::Result<T, String>;
fn err(code: &str) -> String {
    code.into()
}
fn u(v: &Value, k: &str) -> u32 {
    v[k].as_u64().unwrap_or(0) as u32
}
fn n(v: &Value, k: &str) -> usize {
    v[k].as_u64().unwrap_or(0) as usize
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn bytes(v: &Value) -> Vec<u8> {
    v.as_array()
        .map(|a| a.iter().map(|x| x.as_u64().unwrap_or(0) as u8).collect())
        .unwrap_or_default()
}
fn word(d: &[u8], at: usize) -> Result<u32> {
    d.get(at..at + 4)
        .map(|x| u32::from_le_bytes(x.try_into().unwrap()))
        .ok_or_else(|| err("RHO_TRUNCATED"))
}
fn utf16(d: &[u8], strict: bool) -> Result<String> {
    let words: Vec<u16> = d
        .chunks_exact(2)
        .map(|x| u16::from_le_bytes([x[0], x[1]]))
        .collect();
    if strict {
        String::from_utf16(&words).map_err(|_| err("RHO5_UTF16"))
    } else {
        Ok(String::from_utf16_lossy(&words))
    }
}
fn safe_part(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.chars().any(|c| c == '/' || c == '\\' || c < ' ')
}
fn safe_path(name: &str) -> bool {
    name.split('/').all(safe_part)
}
fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.into()
    } else if b.is_empty() {
        a.into()
    } else {
        format!("{}/{}", a, b)
    }
}
fn path_extension(path: &str) -> String {
    path.rsplit_once('.')
        .map(|(_, extension)| extension.to_lowercase())
        .unwrap_or_default()
}
fn loose_path(path: &str, root: &str) -> String {
    let path = path.replace('\\', "/");
    if root.is_empty() {
        return path;
    }
    let prefix = format!("{root}/");
    path.strip_prefix(&prefix).unwrap_or(&path).to_owned()
}
fn allocate_path(paths: &mut HashSet<String>, base: &str, source: &str) -> (String, bool) {
    let mut path = base.to_owned();
    let mut suffix = 2;
    while !paths.insert(path.to_lowercase()) {
        path = format!("{base} [{source} {suffix}]");
        suffix += 1;
    }
    let collision = path != base;
    (path, collision)
}
fn normalize(a: &str) -> String {
    {
        let path = a.replace('\\', "/");
        path.strip_prefix("./")
            .unwrap_or(&path)
            .trim_matches('/')
            .to_string()
    }
}
#[cfg(test)]
fn round_trip(owner: &mut Owner, command: &Value, input: &[u8]) -> Result<Value> {
    let response = run_command(owner, &serde_json::to_vec(command).unwrap(), input)?;
    Ok(serde_json::from_slice::<Value>(&response).unwrap()["value"].take())
}

#[test]
fn archive_descriptor_defaults_and_validation_keep_error_order() {
    let mut owner = Owner::default();
    let index = round_trip(
        &mut owner,
        &json!({"op":"rhoFilesCreate","paths":["A/B"]}),
        &[],
    )
    .unwrap();
    assert_eq!(index, 1);
    for invalid in [json!(0.0), json!(-0.0), json!(-1), json!(1.25), json!(1.0)] {
        assert_eq!(
            round_trip(
                &mut owner,
                &json!({"op":"rhoFilesFind","id":invalid,"path":"a/b","folded":true}),
                &[]
            )
            .unwrap_err(),
            "RESOURCE_ARCHIVE_INDEX_DISPOSED",
        );
    }
    assert_eq!(
        round_trip(
            &mut owner,
            &json!({"op":"rhoFilesFind","id":1,"path":"a/b","folded":true}),
            &[]
        )
        .unwrap(),
        0,
    );
    assert_eq!(
        run_command(&mut owner, br#"{"op":"rhoFilesDrop","id":NaN}"#, &[]).unwrap_err(),
        "RESOURCE_ARCHIVE_JSON",
    );
    assert_eq!(
        run_command(&mut owner, br#"{"op":"unknown"}"#, &[]).unwrap_err(),
        "RESOURCE_ARCHIVE_OPERATION",
    );
    assert_eq!(
        round_trip(
            &mut owner,
            &json!({"op":"vfsBuildRecipe","id":1,"recipe":false}),
            &[]
        )
        .unwrap_err(),
        "VFS_DISPOSED",
    );
    let mount = round_trip(&mut owner, &json!({
        "op":"sourceMounts","mounts":[{"mountPath":"A\\B", "added":{"value":-0.0,"marker":"$native-negative-zero"}}]
    }), &[]).unwrap();
    assert_eq!(mount[0]["mountPath"], "A/B");
    assert_eq!(mount[0]["added"]["marker"], "$native-negative-zero");
    assert_eq!(
        mount[0]["added"]["value"].as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
}

#[test]
fn resource_revision_wire_preserves_casing_and_error_precedence() {
    let revision = "A".repeat(64);
    let mut owner = Owner::default();
    let valid = round_trip(
        &mut owner,
        &json!({"op":"schema","kind":"revisionManifest","value":{
            "version":"rev-a","revision":revision,
            "files":[{"name":"GUI.rho","size":1,"mtimeMs":-0.0,"sha256":revision}]
        }}),
        &[],
    )
    .unwrap();
    assert_eq!(valid["revision"], revision);
    assert_eq!(valid["files"][0]["sha256"], revision.to_lowercase());
    assert_eq!(
        valid["files"][0]["mtimeMs"].as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits(),
    );
    let mut invalid = json!({"op":"schema","kind":"revisionIndex","version":"rev-a",
        "revision":revision.to_lowercase(),"value":{
            "object":true,"version":"rev-a","revision":revision,"rho":true,"rho5":false
        }
    });
    assert_eq!(
        round_trip(&mut owner, &invalid, &[]).unwrap_err(),
        "RESOURCE_INDEX_CONTENT",
    );
    invalid["value"]["rho5"] = json!(true);
    assert_eq!(
        round_trip(&mut owner, &invalid, &[]).unwrap_err(),
        "RESOURCE_INDEX_REVISION",
    );
    invalid["value"]["revision"] = json!(revision.to_lowercase());
    assert_eq!(round_trip(&mut owner, &invalid, &[]).unwrap(), Value::Null);
}

#[derive(Serialize)]
struct Reply<T> {
    value: T,
}
#[derive(Serialize)]
struct ErrorReply {
    error: String,
}

fn encode_reply<T: Serialize>(value: T) -> Result<Vec<u8>> {
    serde_json::to_vec(&Reply { value }).map_err(|_| err("RESOURCE_ARCHIVE_JSON"))
}

fn run_command(owner: &mut Owner, command: &[u8], input: &[u8]) -> Result<Vec<u8>> {
    let mut value: Value =
        serde_json::from_slice(command).map_err(|_| err("RESOURCE_ARCHIVE_JSON"))?;
    if s(&value, "op").starts_with("vfs") {
        let operation = value["op"].take();
        let command = vfs::command::Command::decode(operation.as_str().unwrap(), value);
        vfs::command::dispatch(owner, command, input)
    } else {
        dispatch(owner, decode(&value), input)
    }
}

thread_local! {static OWNER:RefCell<Owner>=RefCell::new(Owner::default());}
// Descriptor and byte buffers are separate: archive payloads never travel via
// JSON. Returned bytes are copied once to the platform before the next call.
pub extern "C" fn resource_archive_abi() -> u32 {
    1
}
pub extern "C" fn resource_archive_reserve(command: u32, input: u32) -> u32 {
    if command > 64 * 1024 * 1024 || input > 512 * 1024 * 1024 {
        return 1;
    }
    OWNER.with(|c| {
        let mut o = c.borrow_mut();
        o.command.resize(command as usize, 0);
        o.input.resize(input as usize, 0);
        o.max_capacities[0] = o.max_capacities[0].max(o.command.capacity());
        o.max_capacities[1] = o.max_capacities[1].max(o.input.capacity());
    });
    0
}
pub extern "C" fn resource_archive_command_ptr() -> *mut u8 {
    OWNER.with(|c| c.borrow_mut().command.as_mut_ptr())
}
pub extern "C" fn resource_archive_input_ptr() -> *mut u8 {
    OWNER.with(|c| c.borrow_mut().input.as_mut_ptr())
}
pub extern "C" fn resource_archive_run() -> u32 {
    OWNER.with(|c| {
        let mut o = c.borrow_mut();
        o.output.clear();
        let command = std::mem::take(&mut o.command);
        let input = std::mem::take(&mut o.input);
        o.in_flight_capacities = [command.capacity(), input.capacity()];
        let result = run_command(&mut o, &command, &input);
        let failed = result.is_err();
        o.json = match result {
            Ok(reply) => reply,
            Err(error) => serde_json::to_vec(&ErrorReply { error }).unwrap_or_default(),
        };
        o.command = command;
        o.input = input;
        o.in_flight_capacities = [0; 2];
        o.last_capacities = [
            o.command.capacity(),
            o.input.capacity(),
            o.output.capacity(),
        ];
        for index in 0..3 {
            o.max_capacities[index] = o.max_capacities[index].max(o.last_capacities[index]);
        }
        if failed {
            1
        } else {
            0
        }
    })
}
pub extern "C" fn resource_archive_result_ptr() -> *const u8 {
    OWNER.with(|c| c.borrow().json.as_ptr())
}
pub extern "C" fn resource_archive_result_len() -> u32 {
    OWNER.with(|c| c.borrow().json.len() as u32)
}
pub extern "C" fn resource_archive_output_ptr() -> *const u8 {
    OWNER.with(|c| c.borrow().output.as_ptr())
}
pub extern "C" fn resource_archive_output_len() -> u32 {
    OWNER.with(|c| c.borrow().output.len() as u32)
}

pub extern "C" fn resource_archive_release() {
    OWNER.with(|c| {
        let mut o = c.borrow_mut();
        o.input = Vec::new();
        o.output = Vec::new();
        o.command = Vec::new();
        o.json = Vec::new();
    });
}

pub fn decode_pack_index(d: &[u8]) -> Result<Vec<u8>> {
    if d.len() < 8 || d.len() > 32 * 1024 * 1024 {
        return Err(err("AAA_SIZE"));
    }
    let length = word(d, 0)? as usize;
    if length < 6 || length > d.len() - 4 {
        return Err(err("AAA_LENGTH"));
    }
    let mut r = Reader::new(&d[4..4 + length]);
    if r.take(1)?[0] != 0x53 {
        return Err(err("AAA_BAD_KR_MAGIC"));
    }
    let mode = r.take(1)?[0];
    if mode & !3 != 0 {
        return Err(err("AAA_MODE"));
    }
    let check = r.u()?;
    let key = if mode & 2 != 0 { r.u()? } else { 0 };
    let size = if mode & 1 != 0 { r.u()? as usize } else { 0 };
    if size > 32 * 1024 * 1024 {
        return Err(err("AAA_DECODED_SIZE"));
    }
    let mut out = r.d[r.at..].to_vec();
    if mode & 2 != 0 {
        out = xor(&out, key);
    }
    if mode & 1 != 0 {
        out = inflate(&out, size, "AAA_ZLIB")?;
        if out.len() != size {
            return Err(err("AAA_DECODED_SIZE"));
        }
    }
    if checksum(&out, 0) != check {
        return Err(err("AAA_HASH_MISMATCH"));
    }
    Ok(out)
}

pub use mounts::{pack_mounts, pack_region, rho5_part_name, PackMount};
pub use rho::RhoArchive;
pub use rho5::Rho5Archive;
