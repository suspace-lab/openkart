//! Cold preview variants on the existing native asset graph. Reward anchors
//! import a child resource at an authored Object47 socket before Scene compile;
//! spray colors edit the authored material through a copy-on-write overlay.
//! No host hierarchy or second scene registry participates in either operation.
use crate::registry::asset_graph;
use openkart_resources::asset_graph::AssetGraph;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, &'static str>;
fn identity(value: &Value) -> Result<u16> {
    value
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .ok_or("Preview object identity")
}

/// Invoked while deriving an unpublished graph. Any failure drops that variant
/// in full; the canonical source and already live instances remain untouched.
pub(crate) fn apply(graph: &mut AssetGraph, options: &Value) -> Result<()> {
    if let Some(rows) = options.get("attachments") {
        let rows = rows
            .as_array()
            .ok_or("Preview attachments must be an array")?;
        if rows.len() > 128 {
            return Err("Preview attachment budget");
        }
        for row in rows {
            let asset = row["asset"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| *v != 0)
                .ok_or("Preview attachment asset handle")?;
            let child = asset_graph(asset).map_err(|_| "Stale preview attachment asset")?;
            attach(
                graph,
                identity(&row["parent"])?,
                &child,
                identity(&row["root"])?,
            )?;
        }
    }
    if let Some(rows) = options.get("materialEmissive") {
        let rows = rows
            .as_array()
            .ok_or("Preview material overrides must be an array")?;
        if rows.len() > 128 {
            return Err("Preview material override budget");
        }
        let mut seen = BTreeSet::new();
        for row in rows {
            let row = row
                .as_array()
                .filter(|row| row.len() == 2)
                .ok_or("Preview material override shape")?;
            let node = identity(&row[0])?;
            if !seen.insert(node) {
                return Err("Duplicate preview material override");
            }
            let emissive = row[1]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or("Preview emissive color word")?;
            tint(graph, node, emissive)?;
        }
    }
    Ok(())
}

fn tint(graph: &mut AssetGraph, node: u16, emissive: u32) -> Result<()> {
    if graph.try_set_track_material_emissive(node, emissive) {
        return Ok(());
    }
    let source = graph
        .object(node)
        .filter(|node| node["kind"] == "node")
        .ok_or("Preview material node missing")?;
    let slot = source["slots"]
        .as_array()
        .and_then(|slots| slots.get(6))
        .ok_or("Preview material slot missing")?
        .clone();
    if graph.resolve(&slot)?["kind"] != "material" {
        return Err("Preview material slot is not a material");
    }
    // The former authored edit changed the actual material occurrence. Preserve
    // aliases inside this variant while COW keeps every other instance intact.
    if let Some(id) = slot.get("$object").or_else(|| slot.get("$objectValue")) {
        graph
            .object_mut(identity(id)?)
            .ok_or("Preview material identity missing")?["emissive"] = json!(emissive);
    } else {
        graph
            .object_mut(node)
            .ok_or("Preview material node missing")?["slots"][6]["emissive"] = json!(emissive);
    }
    Ok(())
}

fn field_ids(graph: &AssetGraph, out: &mut BTreeSet<u16>) {
    if let Some(base) = &graph.base {
        field_ids(base, out);
    }
    out.extend(graph.fields.keys().copied());
}

struct Import<'a> {
    source: &'a AssetGraph,
    objects: BTreeMap<u16, u16>,
    fields: BTreeMap<u16, u16>,
    used_objects: BTreeSet<u16>,
    used_fields: BTreeSet<u16>,
    next_object: u32,
    next_field: u32,
    visiting: BTreeSet<(bool, u16)>,
    object_values: BTreeMap<u16, Value>,
    field_values: BTreeMap<u16, openkart_resources::AssetField>,
}
impl<'a> Import<'a> {
    fn reserve(used: &mut BTreeSet<u16>, next: &mut u32) -> Result<u16> {
        while *next <= u16::MAX as u32 && used.contains(&(*next as u16)) {
            *next += 1;
        }
        let id = u16::try_from(*next).map_err(|_| "Preview combined identity budget")?;
        *next += 1;
        used.insert(id);
        Ok(id)
    }
    fn reference(&mut self, object: bool, old: u16, depth: usize) -> Result<u16> {
        if self.visiting.contains(&(object, old)) {
            return Err("Cyclic preview resource reference");
        }
        if let Some(id) = if object {
            self.objects.get(&old)
        } else {
            self.fields.get(&old)
        } {
            return Ok(*id);
        }
        let id = if object {
            Self::reserve(&mut self.used_objects, &mut self.next_object)?
        } else {
            Self::reserve(&mut self.used_fields, &mut self.next_field)?
        };
        self.visiting.insert((object, old));
        if object {
            let source = self
                .source
                .object(old)
                .ok_or("Dangling preview object reference")?;
            let value = self.value(source, depth + 1)?;
            self.objects.insert(old, id);
            self.object_values.insert(id, value);
        } else {
            use openkart_resources::AssetField;
            let field = self
                .source
                .typed_field(old)
                .ok_or("Dangling preview field reference")?;
            let value = match field {
                AssetField::Data(source) => AssetField::Data(self.value(source, depth + 1)?),
                AssetField::Vertex(mesh) => match mesh.property_id() {
                    Some(old) => {
                        let property = self.reference(true, old, depth + 2)?;
                        AssetField::Vertex(std::sync::Arc::new(mesh.with_property_id(property)))
                    }
                    None => field.clone(),
                },
                _ => field.clone(),
            };
            self.fields.insert(old, id);
            self.field_values.insert(id, value);
        }
        self.visiting.remove(&(object, old));
        Ok(id)
    }
    fn value(&mut self, source: &Value, depth: usize) -> Result<Value> {
        if depth > 512 {
            return Err("Preview import nesting budget");
        }
        match source {
            Value::Array(values) => values.iter().map(|v| self.value(v, depth + 1)).collect(),
            Value::Object(values) => {
                let reference = ["$object", "$objectValue", "$field", "$fieldValue"]
                    .into_iter()
                    .find(|key| values.contains_key(*key));
                if let Some(key) = reference {
                    let id =
                        self.reference(key.starts_with("$object"), identity(&values[key])?, depth)?;
                    let mut result = values.clone();
                    result.insert(key.into(), json!(id));
                    if result.contains_key("id") {
                        result.insert("id".into(), json!(id));
                    }
                    return Ok(Value::Object(result));
                }
                values
                    .iter()
                    .map(|(key, value)| Ok((key.clone(), self.value(value, depth + 1)?)))
                    .collect::<Result<serde_json::Map<_, _>>>()
                    .map(Value::Object)
            }
            _ => Ok(source.clone()),
        }
    }
}

fn attach(graph: &mut AssetGraph, parent: u16, child: &AssetGraph, root: u16) -> Result<()> {
    let socket = graph
        .object(parent)
        .filter(|node| node["kind"] == "node")
        .ok_or("Preview attachment socket missing")?;
    if !graph
        .resolve(&socket["children"])?
        .as_array()
        .is_some_and(|children| children.is_empty())
    {
        return Err("Preview attachment socket must be empty");
    }
    if !child
        .object(root)
        .is_some_and(|node| node["kind"] == "node")
    {
        return Err("Preview attachment root missing");
    }
    let mut used_fields = BTreeSet::new();
    field_ids(graph, &mut used_fields);
    let mut import = Import {
        source: child,
        objects: BTreeMap::new(),
        fields: BTreeMap::new(),
        used_objects: graph.object_ids(),
        used_fields,
        next_object: 0,
        next_field: 0,
        visiting: BTreeSet::new(),
        object_values: BTreeMap::new(),
        field_values: BTreeMap::new(),
    };
    let imported_root = import.reference(true, root, 0)?;
    graph.objects.extend(import.object_values);
    graph.fields.extend(import.field_values);
    graph
        .object_mut(parent)
        .ok_or("Preview attachment socket missing")?["children"] =
        json!([{"$objectValue":imported_root}]);
    // Object47 childOccurrences records the same link for metadata consumers.
    graph.object_mut(parent).unwrap()["childOccurrences"] =
        json!([{"$object":imported_root,"id":imported_root,"encoding":"new"}]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn node(name: &str) -> Value {
        json!({"kind":"node","name":name,"children":[],"slots":[null,null,null,null,null,null,null]})
    }
    fn base() -> Arc<AssetGraph> {
        Arc::new(AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            base: None,
            road_records: Default::default(),
            objects: BTreeMap::from([
                (1, node("root")),
                (2, node("Point01")),
                (3, node("Point01")),
            ])
            .into(),
            fields: BTreeMap::from([(1, json!({"$bytes":[99]}).into())]),
        })
    }
    fn child() -> AssetGraph {
        let mut one = node("same");
        let mut two = node("same");
        one["children"] = json!([{"$objectValue":2}]);
        one["vertices"] = json!({"$fieldValue":1});
        two["vertices"] = json!({"$fieldValue":1});
        AssetGraph {
            root: json!({"root":{"$objectValue":1}}),
            base: None,
            road_records: Default::default(),
            objects: BTreeMap::from([(1, one), (2, two)]).into(),
            fields: BTreeMap::from([(1, json!({"$bytes":[1,2,3]}).into())]),
        }
    }
    #[test]
    fn attachment_uses_exact_socket_and_remaps_aliases_without_mutating_sources() {
        let canonical = base();
        let child = child();
        let mut first = AssetGraph::derived(&canonical);
        attach(&mut first, 2, &child, 1).unwrap();
        assert_eq!(canonical.object(2).unwrap()["children"], json!([]));
        assert_eq!(
            first.object(3).unwrap()["children"],
            json!([]),
            "same name is not the socket identity"
        );
        let root = first
            .resolve(&first.object(2).unwrap()["children"][0])
            .unwrap();
        let other = first.resolve(&root["children"][0]).unwrap();
        assert_eq!(root["name"], other["name"]);
        assert_eq!(
            root["vertices"], other["vertices"],
            "Typed27 sharing survives remap"
        );
        assert_eq!(
            first.resolve(&root["vertices"]).unwrap(),
            &json!({"$bytes":[1,2,3]})
        );
        assert_eq!(first.field(1).unwrap(), &json!({"$bytes":[99]}));
        let mut second = AssetGraph::derived(&canonical);
        attach(&mut second, 3, &child, 1).unwrap();
        assert_eq!(second.object(2).unwrap()["children"], json!([]));
        assert_eq!(
            child.object(1).unwrap()["children"],
            json!([{"$objectValue":2}])
        );
        assert!(attach(&mut first, 2, &child, 1).is_err());
        assert!(attach(&mut first, 500, &child, 1).is_err());
    }
    #[test]
    fn malformed_attachment_fails_before_publishing_any_import() {
        let canonical = base();
        let mut first = AssetGraph::derived(&canonical);
        let mut child = child();
        child.objects.get_mut(&2).unwrap()["children"] = json!([{"$objectValue":1}]);
        assert!(attach(&mut first, 2, &child, 1).is_err());
        assert!(first.objects.is_empty());
        assert!(first.fields.is_empty());
        child.objects.get_mut(&2).unwrap()["children"] = json!([{"$objectValue":55}]);
        assert!(attach(&mut first, 2, &child, 1).is_err());
        assert!(first.objects.is_empty());
    }
    #[test]
    fn material_override_is_cow_and_keeps_actual_property_aliases() {
        let mut source = (*base()).clone();
        source.objects.get_mut(&2).unwrap()["slots"][6] = json!({"$objectValue":4});
        source.objects.get_mut(&3).unwrap()["slots"][6] = json!({"$objectValue":4});
        source
            .objects
            .insert(4, json!({"kind":"material","emissive":7,"controllers":[]}));
        let source = Arc::new(source);
        let mut first = AssetGraph::derived(&source);
        let second = AssetGraph::derived(&source);
        tint(&mut first, 2, 0xff123456).unwrap();
        assert_eq!(first.object(4).unwrap()["emissive"], 0xff123456u32);
        assert_eq!(second.object(4).unwrap()["emissive"], 7);
        assert_eq!(source.object(4).unwrap()["emissive"], 7);
        assert_eq!(
            first
                .resolve(&first.object(3).unwrap()["slots"][6])
                .unwrap()["emissive"],
            0xff123456u32
        );
        assert!(tint(&mut first, 1, 0).is_err());
    }
}
