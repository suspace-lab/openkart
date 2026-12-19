use super::source_field::{SourceField, SourceFieldValue, SourceFieldWriter, SourceMetadata};
use super::{boolean, extent, layout_number, n, nums};
use crate::tree::{CharacterLayout, GraduationLayout, Result};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone)]
pub(crate) struct CompiledLayout<T> {
    pub(crate) layout: T,
    source: SourceField,
}

impl<T: Default> Default for CompiledLayout<T> {
    fn default() -> Self {
        Self {
            layout: T::default(),
            source: SourceField::read(&Value::Null),
        }
    }
}

#[derive(Clone)]
pub(crate) struct CompiledWidgets {
    pub(crate) character: Option<CompiledLayout<CharacterLayout>>,
    pub(crate) graduation: Option<CompiledLayout<GraduationLayout>>,
    pub(crate) adapt_board: Option<bool>,
    pub(crate) button: Option<bool>,
    pub(crate) hit: Option<u32>,
}

impl CompiledWidgets {
    pub(crate) fn source_metadata(&self) -> SourceMetadata {
        let mut fields = SourceMetadata::new();
        if let Some(character) = &self.character {
            fields.insert("character".into(), character.source.clone());
        }
        if let Some(graduation) = &self.graduation {
            fields.insert("graduation".into(), graduation.source.clone());
        }
        for (key, value) in [("adaptBoard", self.adapt_board), ("button", self.button)] {
            if let Some(value) = value {
                fields.insert(key.into(), SourceField::read(&value));
            }
        }
        if let Some(hit) = self.hit {
            fields.insert("hit".into(), SourceField::read(&f64::from(hit)));
        }
        fields
    }

    pub(crate) fn changed(
        mut self,
        before: &SourceMetadata,
        after: &SourceMetadata,
    ) -> Option<Self> {
        self.character = self
            .character
            .filter(|_| before.get("character") != after.get("character"));
        self.graduation = self
            .graduation
            .filter(|_| before.get("graduation") != after.get("graduation"));
        self.adapt_board = self
            .adapt_board
            .filter(|_| before.get("adaptBoard") != after.get("adaptBoard"));
        self.button = self
            .button
            .filter(|_| before.get("button") != after.get("button"));
        self.hit = self.hit.filter(|_| before.get("hit") != after.get("hit"));
        (self.character.is_some()
            || self.graduation.is_some()
            || self.adapt_board.is_some()
            || self.button.is_some()
            || self.hit.is_some())
        .then_some(self)
    }
}

struct CharacterSource<'a> {
    layout: &'a CharacterLayout,
    characters: &'a str,
    texture: [SourceField; 2],
}

impl SourceFieldValue for CharacterSource<'_> {
    fn encode(&self, out: &mut SourceFieldWriter) {
        let layout = self.layout;
        out.object(14);
        out.field("centerAlign", &layout.center_align);
        out.field("fontCharacters", self.characters);
        out.field("fontHeight", &layout.glyph_height);
        out.field("fontWidth", &layout.glyph_width);
        out.field("fontX", &layout.glyph_x);
        out.field("fontY", &layout.glyph_y);
        out.field("left", &layout.left);
        out.field("right", &layout.right);
        out.field("rightAlign", &layout.right_align);
        out.field("rowWidth", &layout.row_width);
        out.field("spaceOffset", &layout.space_offset);
        out.field("textureHeight", &self.texture[1]);
        out.field("textureWidth", &self.texture[0]);
        out.field("top", &layout.top);
    }
}

pub(super) fn character(
    attrs: &BTreeMap<String, String>,
    dimensions: [f64; 2],
    texture: [SourceField; 2],
) -> Result<CompiledLayout<CharacterLayout>> {
    let (width, height) = extent(attrs, dimensions)?;
    let size = nums(attrs, "fontSize", "", 2, true)?;
    let origin = nums(attrs, "fontPos", "0 0", 2, true)?;
    let flexible = boolean(attrs, "flexible")?;
    let characters = attrs
        .get("fontStr")
        .filter(|value| !value.is_empty())
        .ok_or("Missing UI fontStr")?;
    let mut layout = CharacterLayout {
        left: 0.,
        top: 0.,
        right: width,
        glyph_width: if flexible {
            width as f32 as f64
        } else {
            size[0]
        },
        glyph_height: if flexible {
            height as f32 as f64
        } else {
            size[1]
        },
        glyph_x: origin[0],
        glyph_y: origin[1],
        space_offset: n(attrs, "spaceOffset", 0.)?,
        center_align: boolean(attrs, "centerAlign")?,
        right_align: boolean(attrs, "rightAlign")?,
        row_width: if boolean(attrs, "allowVertical")? {
            dimensions[0]
        } else {
            800.
        },
        glyphs: characters.chars().map(u32::from).collect(),
    };
    let source = SourceField::read(&CharacterSource {
        layout: &layout,
        characters,
        texture,
    });
    for field in [
        &mut layout.right,
        &mut layout.glyph_width,
        &mut layout.glyph_height,
        &mut layout.glyph_x,
        &mut layout.glyph_y,
        &mut layout.space_offset,
        &mut layout.row_width,
    ] {
        *field = layout_number(*field);
    }
    Ok(CompiledLayout { layout, source })
}

struct GraduationUv([f64; 4]);

impl SourceFieldValue for GraduationUv {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(4);
        out.field("bottom", &self.0[3]);
        out.field("left", &self.0[0]);
        out.field("right", &self.0[2]);
        out.field("top", &self.0[1]);
    }
}

impl SourceFieldValue for GraduationLayout {
    fn encode(&self, out: &mut SourceFieldWriter) {
        out.object(9);
        out.field("axisX", &self.axis_x);
        out.field("axisY", &self.axis_y);
        out.field("height", &self.height);
        out.field("maxDegree", &self.max_degree);
        out.field("maxValue", &self.max_value);
        out.field("minDegree", &self.min_degree);
        out.field("minValue", &self.min_value);
        out.field("uv", &GraduationUv(self.uv));
        out.field("width", &self.width);
    }
}

pub(super) fn graduation(
    attrs: &BTreeMap<String, String>,
    dimensions: [f64; 2],
) -> Result<CompiledLayout<GraduationLayout>> {
    let (width, height) = extent(attrs, dimensions)?;
    let axis = nums(attrs, "axis", "0 0", 2, true)?;
    let f = |n: f64| n as f32 as f64;
    let uv = if attrs.contains_key("uvRect") {
        let values = nums(attrs, "uvRect", "", 4, true)?;
        std::array::from_fn(|index| f(f(values[index]) / f(dimensions[index % 2])))
    } else {
        [0., 0., 1., 1.]
    };
    let mut layout = GraduationLayout {
        width,
        height,
        axis_x: axis[0],
        axis_y: axis[1],
        min_degree: n(attrs, "minDegree", 0.)?,
        max_degree: n(attrs, "maxDegree", 1.)?,
        min_value: n(attrs, "minValue", 0.)?,
        max_value: n(attrs, "maxValue", 1.)?,
        uv,
    };
    let source = SourceField::read(&layout);
    for field in [
        &mut layout.width,
        &mut layout.height,
        &mut layout.axis_x,
        &mut layout.axis_y,
        &mut layout.min_degree,
        &mut layout.max_degree,
        &mut layout.min_value,
        &mut layout.max_value,
    ] {
        *field = layout_number(*field);
    }
    layout.uv = uv.map(layout_number);
    Ok(CompiledLayout { layout, source })
}
