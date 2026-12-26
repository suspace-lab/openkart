use super::*;
use openkart_native_ui::host_tree::xml_attr;

pub(in super::super) struct Sprite(pub u32, pub u32, pub Vec<u8>);

impl Sprite {
    fn crop(&self, uv: &str) -> Option<Self> {
        let [l, t, r, b]: [u32; 4] = uv
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()?;
        if l >= r || t >= b || r > self.0 || b > self.1 {
            return None;
        }
        let mut pixels = Vec::new();
        for y in t..b {
            let at = (y * self.0 + l) as usize * 4;
            pixels.extend_from_slice(&self.2[at..at + (r - l) as usize * 4]);
        }
        Some(Self(r - l, b - t, pixels))
    }
}

fn png(client: &mut Client<'_>, folder: &str, token: &str) -> Option<Sprite> {
    if !token
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
    {
        return None;
    }
    let bytes = client.find(&format!("{folder}/{token}.png")).ok()??;
    let (w, h, data) = openkart_resources::image_codecs::decode_png(&bytes).ok()?;
    Some(Sprite(w, h, data))
}

fn child<'a>(root: &'a Value, names: &[&str]) -> Option<&'a Value> {
    root["children"]
        .as_array()?
        .iter()
        .find(|n| n["name"].as_str().is_some_and(|s| names.contains(&s)))
}

pub(super) fn arrows(
    client: &mut Client<'_>,
    tree: &mut Value,
    folder: &str,
    frames: Option<&(String, Value)>,
) -> [[Option<Sprite>; 4]; 2] {
    let mut sheets = std::collections::HashMap::new();
    ["Left", "Right"].map(|side| {
        let name = if side == "Left" {
            "leftKartPage"
        } else {
            "rightKartPage"
        };
        let stem = openkart_native_ui::host_tree::find_xml_mut(tree, name)
            .and_then(|node| xml_attr(node, "autoLoadImage"));
        std::array::from_fn(|i| {
            if let Some(stem) = stem {
                return png(
                    client,
                    folder,
                    &openkart_native_ui::tree_source::image_state(stem, i as u32 + 1),
                );
            }
            let (path, root) = frames?;
            let frame = child(
                root,
                &[&format!("Bullet{side}Button"), &format!("Bullet{side}")],
            )?;
            let states: [&[&str]; 4] = [
                &["Normal"],
                &["MouseOn", "MouseOver"],
                &["Clicked"],
                &["Disabled", "Disable"],
            ];
            let state = child(frame, states[i])?;
            let texture = xml_attr(state, "texture")?;
            let folder = path.rsplit_once('/')?.0;
            sheets
                .entry(texture.to_owned())
                .or_insert_with(|| png(client, folder, texture))
                .as_ref()?
                .crop(xml_attr(state, "clientUV")?)
        })
    })
}
