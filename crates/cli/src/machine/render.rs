use super::*;
use openkart_runtime::AssetKind;

#[derive(Debug, Subcommand)]
pub enum Render {
    /// Render one exact pack asset to a new transparent PNG. For interactive 3D use session --showroom.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Preview {
        #[command(flatten)]
        pack: catalog::Pack,
        /// Asset type to preview.
        #[arg(long,value_parser=["kart","character","track"])]
        kind: String,
        /// Exact catalog asset ID.
        #[arg(long)]
        id: String,
        /// Numeric equipment row for the selected kart (kart previews only).
        #[arg(long)]
        kart_item_id: Option<u16>,
        /// Image width and height in pixels.
        #[arg(long,value_parser=crate::session::size,value_name="WxH")]
        size: [u32; 2],
        /// Absolute path for a new transparent PNG.
        #[arg(long)]
        output: PathBuf,
    },
}
pub(super) fn execute(
    Render::Preview {
        pack,
        kind,
        id,
        kart_item_id,
        size,
        output,
    }: Render,
) -> Result<Value, Failure> {
    if !output.is_absolute()
        || output
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("png"))
        || (kind != "kart" && kart_item_id.is_some())
    {
        return Err(Failure::usage(
            "Expected absolute PNG output and kart-only row",
        ));
    }
    if output.symlink_metadata().is_ok() {
        return Err(Failure::new(
            5,
            "already_exists",
            "Output exists",
            Some("--output"),
        ));
    }
    if output.parent().is_none_or(|dir| !dir.is_dir()) {
        return Err(Failure::new(
            6,
            "io_error",
            "Missing output directory",
            Some("--output"),
        ));
    }

    let asset = match kind.as_str() {
        "kart" => AssetKind::Kart,
        "character" => AssetKind::Character,
        _ => AssetKind::Track,
    };
    let unknown = || Failure::new(3, "not_found", "Unknown asset or kart row", Some("--id"));
    let backend = if let Some(root) = &pack.content {
        let source = catalog::open_content(root)?;
        let rows = source.catalog();
        let found = match asset {
            AssetKind::Kart => rows.karts.contains_key(&id),
            AssetKind::Character => rows.characters.contains_key(&id),
            AssetKind::Track => rows.tracks.contains_key(&id),
        };
        if !found {
            return Err(unknown());
        }
        if kart_item_id.is_some() {
            return Err(Failure::new(
                4,
                "missing_capability",
                "Missing equipment catalog",
                Some("--kart-item-id"),
            ));
        }
        let model = source
            .model(
                match asset {
                    AssetKind::Kart => openkart_content::Kind::Kart,
                    AssetKind::Character => openkart_content::Kind::Character,
                    AssetKind::Track => openkart_content::Kind::Track,
                },
                &id,
            )
            .map_err(catalog::content_error)?;
        openkart_runtime::viewer::render_model_preview(
            &model,
            asset == AssetKind::Track,
            size,
            &output,
        )
    } else {
        let (snapshot, client, catalog) = catalog::load(&pack)?;
        if !catalog.entries(asset).iter().any(|e| e.id == id)
            || kart_item_id.is_some_and(|row| !snapshot.kart_rows(&id).contains(&row))
        {
            return Err(unknown());
        }
        openkart_runtime::render_preview(client, &catalog, asset, &id, size, &output)
    }
    .map_err(|_| {
        Failure::new(
            6,
            "unsupported",
            "Cannot render this scene or commit the PNG",
            None,
        )
    })?;
    Ok(
        json!({"schema":"openkart.render-result/1","kind":kind,"id":id,"width":size[0],"height":size[1],"view":if kind=="track"{"topDown"}else{"threeQuarter"},"rendererRevision":1,"backend":backend,"warnings":[],"artifact":{"format":"png","alpha":true,"path":output}}),
    )
}
