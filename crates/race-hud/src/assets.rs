//! Requirements shared by desktop and WASM HUD asset adapters.
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    Required,
    Optional,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetError {
    pub pack: String,
    pub component: String,
    pub path: String,
    pub reason: String,
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} HUD {} [{}]: {}",
            self.pack, self.component, self.path, self.reason
        )
    }
}

impl std::error::Error for AssetError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthoredSource {
    pub layout: &'static str,
    pub widget: String,
    pub template: String,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthoredAssetError {
    pub pack: String,
    pub source: AuthoredSource,
    pub reason: String,
}

impl fmt::Display for AuthoredAssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} HUD {} widget {} [{} in {}]: {}",
            self.pack,
            self.source.layout,
            self.source.widget,
            self.source.token,
            self.source.template,
            self.reason
        )
    }
}

impl std::error::Error for AuthoredAssetError {}

impl AuthoredSource {
    pub fn resolve<T>(
        &self,
        pack: &str,
        outcome: Result<Option<T>, String>,
    ) -> Result<T, AuthoredAssetError> {
        match outcome {
            Ok(Some(value)) => Ok(value),
            outcome => Err(AuthoredAssetError {
                pack: pack.to_owned(),
                source: self.clone(),
                reason: outcome
                    .err()
                    .unwrap_or_else(|| "required asset or node is missing".into()),
            }),
        }
    }
}

/// Optional assets may be absent. A present but malformed asset is always an
/// error, so a damaged pack can be distinguished from an authored omission.
pub fn resolve<T>(
    requirement: Requirement,
    pack: &str,
    component: &str,
    path: &str,
    outcome: Result<Option<T>, String>,
) -> Result<Option<T>, AssetError> {
    let error = |reason| AssetError {
        pack: pack.to_owned(),
        component: component.to_owned(),
        path: path.to_owned(),
        reason,
    };
    match outcome {
        Ok(Some(value)) => Ok(Some(value)),
        Ok(None) if requirement == Requirement::Optional => Ok(None),
        Ok(None) => Err(error("required asset or geometry is missing".into())),
        Err(reason) => Err(error(reason)),
    }
}

pub struct ImageAsset {
    pub token: String,
    pub candidates: Vec<String>,
    pub requirement: Requirement,
}

/// Keep the logical slot ID (31) for inventory, blink and scanner bindings.
/// Each face can fall back independently if the pack omits the kart artwork.
pub fn prefer_animal_booster(images: &mut [ImageAsset], icon: u16) {
    for image in images {
        let prefix = match image.token.as_str() {
            "openkart_item31" => "animal",
            "openkart_itemd31" => "animald",
            _ => continue,
        };
        image
            .candidates
            .splice(0..0, slot_candidates(&format!("{prefix}{icon}")));
    }
}

fn slot_candidates(asset: &str) -> Vec<String> {
    ["item/slot", "item_/slot"]
        .into_iter()
        .flat_map(|root| ["png", "dds", "tga"].map(|ext| format!("{root}/{asset}.{ext}")))
        .collect()
}

pub fn overlay_images(slot_frame: &str, modern: bool) -> Vec<ImageAsset> {
    overlay_images_with_items(slot_frame, modern, &[6, 14])
}

pub fn overlay_images_with_items(
    slot_frame: &str,
    modern: bool,
    item_ids: &[u32],
) -> Vec<ImageAsset> {
    let mut assets = vec![ImageAsset {
        token: "openkart_slot_frame".into(),
        candidates: vec![
            slot_frame.to_owned(),
            slot_frame.replacen("item/", "item_/", 1),
        ],
        requirement: Requirement::Required,
    }];
    for art in crate::slots::LockArt::ALL {
        assets.push(ImageAsset {
            token: format!("openkart_{}", art.asset()),
            candidates: slot_candidates(art.asset()),
            requirement: Requirement::Optional,
        });
    }
    let mut ids = std::collections::BTreeSet::from([6, 14]);
    ids.extend(item_ids.iter().copied());
    for id in ids {
        for disabled in [false, true] {
            let asset = format!("item{}{}", if disabled { "d" } else { "" }, id);
            let required = id == 6 || id == 14;
            assets.push(ImageAsset {
                token: format!("openkart_{asset}"),
                candidates: slot_candidates(&asset),
                requirement: if required && (!modern || !disabled) {
                    Requirement::Required
                } else {
                    Requirement::Optional
                },
            });
        }
    }
    if modern {
        assets.extend([
            ImageAsset {
                token: "big_num".into(),
                candidates: vec![
                    "stage_/speedIndiGame/big_num.png".into(),
                    "stage_/common/big_num.png".into(),
                ],
                requirement: Requirement::Required,
            },
            ImageAsset {
                token: "st".into(),
                candidates: vec!["stage_/speedIndiGame/st.png".into()],
                requirement: Requirement::Required,
            },
        ]);
    }
    assets
}

pub const CLASSIC_FINISH_SCENES: &[&str] = &["stage_/common/action/finish@zz.1s"];

/// An unnamed surface uses the material color. Named scene textures are
/// authored dependencies of the selected scene variant.
pub fn scene_texture(name: Option<&str>) -> Requirement {
    if name.is_some_and(|name| !name.is_empty()) {
        Requirement::Required
    } else {
        Requirement::Optional
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_assets_identify_missing_and_malformed_bindings_for_both_families() {
        for (pack, modern) in [("p3553", true), ("p872", false)] {
            let assets = overlay_images("item/slot/slot.png", modern);
            let slot = &assets[0];
            let path = &slot.candidates[0];
            let missing =
                resolve::<()>(slot.requirement, pack, &slot.token, path, Ok(None)).unwrap_err();
            assert_eq!(
                (
                    missing.pack.as_str(),
                    missing.component.as_str(),
                    missing.path.as_str()
                ),
                (pack, slot.token.as_str(), path.as_str())
            );
            let malformed = resolve::<()>(
                slot.requirement,
                pack,
                &slot.token,
                path,
                Err("truncated image".into()),
            )
            .unwrap_err();
            assert_eq!(malformed.reason, "truncated image");
            assert_eq!(scene_texture(None), Requirement::Optional);
            assert_eq!(scene_texture(Some("gauge")), Requirement::Required);
            let optional = resolve::<()>(
                Requirement::Optional,
                pack,
                "variant",
                "optional.dds",
                Ok(None),
            )
            .unwrap();
            assert!(optional.is_none());
        }
    }

    #[test]
    fn arbitrary_item_ids_resolve_normal_and_disabled_slot_textures() {
        let mut assets = overlay_images_with_items("item/slot/slot.png", false, &[31]);
        prefer_animal_booster(&mut assets, 241);
        let normal = assets
            .iter()
            .find(|asset| asset.token == "openkart_item31")
            .unwrap();
        let disabled = assets
            .iter()
            .find(|asset| asset.token == "openkart_itemd31")
            .unwrap();
        assert_eq!(normal.candidates[0], "item/slot/animal241.png");
        assert_eq!(disabled.candidates[0], "item/slot/animald241.png");
        assert!(normal.candidates.contains(&"item/slot/item31.png".into()));
        assert!(disabled
            .candidates
            .contains(&"item_/slot/itemd31.png".into()));
        assert_eq!(normal.requirement, Requirement::Optional);
        assert_eq!(disabled.requirement, Requirement::Optional);
    }
}
