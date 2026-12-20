use super::*;
use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr, xml_attr};
use openkart_race_hud::{document::row_attr, enchant_intro::EnchantIntro};

#[derive(Default)]
pub(in crate::host::hud) struct OpeningWindows {
    clock: EnchantIntro,
    nodes: Vec<u32>,
    rect: [f64; 4],
}

fn visible_names<'a>(desc: &'a Value, ids: &[u16]) -> Vec<&'a str> {
    let mut seen = BTreeSet::new();
    ids.iter()
        .filter_map(|&id| {
            if id == 0 || !seen.insert(id) {
                return None;
            }
            let tune = desc["children"].as_array()?.iter().find(|tune| {
                let number = |key| xml_attr(tune, key).and_then(|v| v.parse::<u16>().ok());
                tune["name"] == "Tune"
                    && number("groupId") == Some(id / 100)
                    && number("id") == Some(id % 100)
                    && !matches!(xml_attr(tune, "inGameVisible"), Some("false" | "0"))
            })?;
            xml_attr(tune, "name").filter(|name| !name.is_empty())
        })
        .take(10)
        .collect()
}

impl OpeningWindows {
    pub(super) fn load(client: &mut Client<'_>, ids: &[u16]) -> Result<(Vec<Value>, Self), String> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let path = format!("zeta_/{}/enchant/desc.xml", client.pack_region());
        let (_, desc) = load_bml_xml(client, &[path])?.ok_or("Missing enchant descriptions")?;
        let names = visible_names(&desc, ids);
        if names.is_empty() {
            return Ok(Default::default());
        }
        let (_, template) = load_bml_xml(client, &["gui_/windowTemplate/enchant.bml".into()])?
            .ok_or("Missing enchant template")?;
        let rect = xml_attr(&template, "windowRect")
            .ok_or("Missing enchant rectangle")?
            .split_whitespace()
            .map(str::parse::<f64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
            .try_into()
            .map_err(|_| "Invalid enchant rectangle")?;
        let mut windows = Vec::new();
        for (index, text) in names.into_iter().enumerate() {
            let mut window = template.clone();
            set_xml_attr(&mut window, "name", &format!("openingTune{index}"));
            set_xml_attr(&mut window, "visible", "false");
            let label = find_xml_mut(&mut window, "effect").ok_or("Missing enchant label")?;
            set_xml_attr(label, "name", "openingTuneLabel");
            set_xml_attr(label, "text", text);
            windows.push(window);
        }
        Ok((
            windows,
            Self {
                rect,
                ..Default::default()
            },
        ))
    }

    pub(super) fn bind(&mut self, source: &mut Value, fonts: &FontBank) -> Result<(), String> {
        for row in source["nodes"].as_array_mut().ok_or("Missing HUD nodes")? {
            match row_attr(row, "name") {
                Some("openingTuneLabel") => {
                    let text = row_attr(row, "text").unwrap_or_default().to_owned();
                    let font = row_attr(row, "textRender").unwrap_or("default");
                    // The desktop rasterizer supports bitmap filters. Use the same
                    // pack's outlined bitmap face for vector-only labels.
                    let metrics = if let Some(metrics) = fonts.text_metrics(font, &text) {
                        metrics
                    } else {
                        let metrics = fonts
                            .text_metrics("outline", &text)
                            .ok_or("Missing outlined enchant font")?;
                        for attr in row["attrs"]
                            .as_array_mut()
                            .ok_or("Invalid label attributes")?
                        {
                            if attr[0] == "textRender" {
                                attr[1] = "outline".into();
                            }
                        }
                        metrics
                    };
                    row["meta"]["font"] = metrics;
                    row["meta"]["displayText"] = text.into();
                }
                Some(name) if name.starts_with("openingTune") => {
                    self.nodes
                        .push(row["id"].as_u64().ok_or("Missing enchant node ID")? as u32);
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn update(
        &mut self,
        obs: &FrameObservation,
        layout: &DisplayLayout,
        pending: &mut HashMap<(u32, &'static str), String>,
    ) -> Result<(), String> {
        if self.nodes.is_empty() {
            return Ok(());
        }
        let draws = self.clock.plan_p3563(
            obs.revision.generation,
            self.nodes.len(),
            self.rect,
            [layout.canvas_width, layout.canvas_height],
            obs.time_ms,
            obs.countdown_start_ms,
        )?;
        let [l, t, r, b] = self.rect;
        for (&node, draw) in self.nodes.iter().zip(draws) {
            pending.insert((node, "visible"), draw.visible.to_string());
            if draw.visible {
                let [x, y] = draw.offset;
                pending.insert(
                    (node, "windowRect"),
                    format!("{} {} {} {}", l + x, t + y, r + x, b + y),
                );
            }
        }
        Ok(())
    }
}

#[test]
fn opening_tunes_filter_hidden_missing_and_repeated_ids_in_order() {
    let tune = |id: &str, visible: &str| {
        json!({"name":"Tune","attributes":[
        {"name":"groupId","value":"42"},{"name":"id","value":id},
        {"name":"name","value":id},{"name":"inGameVisible","value":visible}]})
    };
    let desc = json!({"children":[tune("1","false"),tune("2","true"),tune("3","true")]});
    assert_eq!(
        visible_names(&desc, &[4203, 4201, 4202, 4203, 4299]),
        ["3", "2"]
    );
    assert!(visible_names(&desc, &[]).is_empty());
    assert!(visible_names(&desc, &[4201, 4299]).is_empty());
}
