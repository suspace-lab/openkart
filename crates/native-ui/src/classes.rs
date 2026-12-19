//! Shared layout capabilities for UI window classes.
//!
//! Controls that share sizing and arrangement behavior are grouped into
//! [`LayoutClass`]; controls without layout behavior need no Rust runtime
//! object. The in-repo field schema at `tree/ui_field_schema.json` indexes the
//! projected field capabilities for each class.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LayoutClass {
    Window,
    Grid,
    Label,
}

pub fn layout_class(kind: &str) -> LayoutClass {
    match kind {
        // GridSelector variants share the same grid layout geometry.
        "GridSelector" | "GridSelectorEx" | "GridSelectorDivLoad" => LayoutClass::Grid,
        // ColorLabel derives from Label, so it uses the same label layout.
        "Label" | "ColorLabel" => LayoutClass::Label,
        _ => LayoutClass::Window,
    }
}

pub fn grid_dimensions(columns: f64, rows: f64) -> Result<(f64, f64), String> {
    if !columns.is_finite()
        || !rows.is_finite()
        || columns <= 0.
        || columns.fract() != 0.
        || rows < 0.
        || rows.fract() != 0.
    {
        return Err("Invalid UI grid capacity".into());
    }
    Ok((columns, rows))
}
