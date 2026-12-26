//! Original P3563 room status and dialog templates on the retained race HUD.
use super::*;
use openkart_native_ui::host_tree::{find_xml_mut, set_xml_attr as set, xml_attr};
use openkart_race_hud::{
    document::row_attr,
    pause_menu::{locale, string_bag_text},
};

const ROOTS: [&str; 3] = [
    "stage_/mqReady",
    "stage_/common",
    "dialog2_/customMessageBox",
];
const WAITING: &str = "room.notice.waiting";
const LEAVE: &str = "room.notice.leave";
const DISCONNECTED: &str = "room.notice.disconnected";
const WAITING_TEXT: &str = "room.notice.waiting.text";
const COUNTDOWN: &str = "room.notice.waiting.countdown";
const LEAVE_CAPTION: &str = "room.notice.leave.caption";
const LEAVE_TEXT: &str = "room.notice.leave.text";
const LEAVE_OK: &str = "room.notice.leave.ok";
const LEAVE_CANCEL: &str = "room.notice.leave.cancel";
const DISCONNECTED_CAPTION: &str = "room.notice.disconnected.caption";
const DISCONNECTED_TEXT: &str = "room.notice.disconnected.text";
const DISCONNECTED_OK: &str = "room.notice.disconnected.ok";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomNotice {
    Waiting,
    WaitingForDrivers(u32),
    Leave,
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomNoticeAction {
    ConfirmLeave,
    CancelLeave,
    AcknowledgeDisconnect,
}

fn load(client: &mut Client<'_>, path: &str) -> Result<Value, String> {
    load_bml_xml(client, &[path.to_owned()])?
        .map(|(_, template)| template)
        .ok_or_else(|| format!("Missing {path}"))
}

fn keep_branch(node: &mut Value, name: &str) -> bool {
    if xml_attr(node, "name") == Some(name) {
        return true;
    }
    let Some(children) = node["children"].as_array_mut() else {
        return false;
    };
    children.retain_mut(|child| keep_branch(child, name));
    !children.is_empty()
}

fn bind_text(node: &mut Value, name: &str, field: &str, text: &str) {
    set(node, "name", name);
    set(node, field, text);
    set(node, "literalText", "true");
}

pub(super) fn is_window(node: &Value) -> bool {
    matches!(xml_attr(node, "name"), Some(WAITING | LEAVE | DISCONNECTED))
}

pub(super) fn windows(client: &mut Client<'_>) -> Result<[Value; 3], String> {
    let bag = load(client, "etc_/baseStringBag.xml")?;
    let lang = locale(client.region(), client.pack_region()).to_owned();
    let text = |key: &str| -> Result<&str, String> {
        string_bag_text(&bag, key, &lang)
            .or_else(|| string_bag_text(&bag, key, client.pack_region()))
            .ok_or_else(|| format!("Missing original room notice text {key}"))
    };
    let waiting_text = text("#sb(ssWaiting)")?;
    let leave_text = text("#sb(gameOutWarning)")?;
    let disconnect_text = text("#sb(disconnectError)")?;
    let countdown = text("#sb(waitingForOtherPlayers)")?;
    let leave_title = text("#sb(notice)")?;
    let disconnect_title = text("#sb(communicationErrorCaption)")?;
    let ok = text("#sb(ok)")?;
    let cancel = text("#sb(cancel)")?;

    // The direct lobby supplies readiness, so only the pack's status control
    // and its layout ancestors belong in the existing race presentation.
    let mut waiting = load(client, &format!("{}/stage_window@zz.bml", ROOTS[0]))?;
    if !keep_branch(&mut waiting, "sessionStateStr") {
        return Err("Missing original waiting status".into());
    }
    let outline = find_xml_mut(&mut waiting, "windowOutline")
        .ok_or("Missing original ready status layout")?;
    set(outline, "image", "");
    bind_text(
        find_xml_mut(&mut waiting, "sessionStateStr").ok_or("Missing waiting status text")?,
        WAITING_TEXT,
        "text",
        waiting_text,
    );

    // The delayed race-stage timer is drawn separately from the ready-room
    // status. Anchor its original (10, 575) position to the 600-high frame.
    waiting["children"]
        .as_array_mut()
        .ok_or("Missing waiting container")?
        .push(json!({
            "name": "Label", "text": "", "children": [],
            "attributes": [
                {"name": "name", "value": COUNTDOWN},
                {"name": "leftTopWH", "value": "10 0 600 25"},
                {"name": "align", "value": "bottom"},
                {"name": "textRender", "value": "outline16"},
                {"name": "textColor", "value": "white"},
                {"name": "textColor2", "value": "black"},
                {"name": "text", "value": countdown},
                {"name": "literalText", "value": "true"}
            ]
        }));

    let dialog = load(client, &format!("{}/mq_dialog@zz.bml", ROOTS[2]))?;
    // Resolve the pack's primary button frame before localizing and assigning
    // unique action names to the two instances of the same dialog.
    let packet = json!({
        "dialect": "Monocoque",
        "root": dialog,
        "theme": load(client, "gui_/monocoque/config.bml")?,
    });
    let mut compiled = openkart_native_ui::dialect::template(
        &serde_json::to_vec(&packet).map_err(|e| e.to_string())?,
    )?;
    let dialog = compiled
        .get_mut("tree")
        .ok_or("Missing themed room dialog")?
        .take();
    let mut leave = dialog.clone();
    let mut disconnected = dialog;
    for (window, heading, body, button) in [
        (
            &mut leave,
            (LEAVE_CAPTION, leave_title),
            (LEAVE_TEXT, leave_text),
            LEAVE_OK,
        ),
        (
            &mut disconnected,
            (DISCONNECTED_CAPTION, disconnect_title),
            (DISCONNECTED_TEXT, disconnect_text),
            DISCONNECTED_OK,
        ),
    ] {
        let caption = find_xml_mut(window, "captionWnd").ok_or("Missing room dialog caption")?;
        bind_text(caption, heading.0, "caption", heading.1);
        let confirm = button == LEAVE_OK;
        if confirm {
            set(
                find_xml_mut(caption, "iconPanel").ok_or("Missing warning icon")?,
                "texture",
                "\u{b300}\u{d654}\u{c0c1}\u{c790}\u{acbd}\u{ace0}",
            );
        }
        bind_text(
            find_xml_mut(caption, "textLabel").ok_or("Missing dialog text")?,
            body.0,
            "text",
            body.1,
        );
        let accept = find_xml_mut(caption, "okButton").ok_or("Missing confirmation button")?;
        bind_text(accept, button, "text", ok);
        set(accept, "adjust", if confirm { "-75 0" } else { "0 0" });
        let dismiss = find_xml_mut(caption, "cancelButton").ok_or("Missing cancel button")?;
        if confirm {
            bind_text(dismiss, LEAVE_CANCEL, "text", cancel);
            set(dismiss, "adjust", "75 0");
        } else {
            set(dismiss, "visible", "false");
        }
        set(
            find_xml_mut(caption, "errorButton").ok_or("Missing error button")?,
            "visible",
            "false",
        );
    }

    let mut windows = [waiting, leave, disconnected];
    for (window, name) in windows.iter_mut().zip([WAITING, LEAVE, DISCONNECTED]) {
        set(window, "name", name);
        set(window, "visible", "false");
    }
    Ok(windows)
}

pub(in crate::host::hud) struct Bindings {
    windows: [(u32, RoomNotice); 3],
    waiting_text: u32,
    countdown: u32,
    countdown_prefix: String,
    leave_ok: u32,
    leave_cancel: u32,
    disconnect_ok: u32,
}

impl Bindings {
    pub(super) fn bind(
        doc: &mut openkart_race_hud::document::HudUiDocument,
        fonts: &FontBank,
    ) -> Result<Self, String> {
        doc.roots.extend(ROOTS.map(str::to_owned));
        let rows = doc.source["nodes"]
            .as_array_mut()
            .ok_or("Missing room notice nodes")?;
        for row in rows.iter_mut() {
            let (field, action) = match row_attr(row, "name") {
                Some(LEAVE_CAPTION | DISCONNECTED_CAPTION) => ("caption", false),
                Some(LEAVE_OK | LEAVE_CANCEL | DISCONNECTED_OK) => ("text", true),
                Some(COUNTDOWN | WAITING_TEXT | LEAVE_TEXT | DISCONNECTED_TEXT) => ("text", false),
                _ => continue,
            };
            let text = row_attr(row, field).unwrap_or_default().to_owned();
            if let Some(stem) = row_attr(row, "autoLoadImage") {
                for state in 1..=4 {
                    let token = openkart_native_ui::tree_source::image_state(stem, state);
                    if !doc.asset_tokens.contains(&token) {
                        doc.asset_tokens.push(token);
                    }
                }
            }
            let glyphs = if row_attr(row, "name") == Some(COUNTDOWN) {
                format!("{text} 0123456789")
            } else {
                text.clone()
            };
            let (font, metrics) = row_attr(row, "textRender")
                .into_iter()
                .chain(["default", "outline"])
                .find_map(|font| {
                    fonts
                        .text_metrics(font, &glyphs)
                        .map(|m| (font.to_owned(), m))
                })
                .ok_or_else(|| format!("Missing font for room notice {text}"))?;
            let attrs = row["attrs"]
                .as_array_mut()
                .ok_or("Missing room notice attributes")?;
            attrs.retain(|attr| attr[0] != "textRender");
            attrs.push(json!(["textRender", font]));
            row["meta"]["font"] = metrics;
            row["meta"]["displayText"] = text.into();
            row["meta"]["action"] = action.into();
        }
        let node = |name| -> Result<u32, String> {
            rows.iter()
                .find(|row| row_attr(row, "name") == Some(name))
                .and_then(|row| row["id"].as_u64())
                .map(|id| id as u32)
                .ok_or_else(|| format!("Missing room notice {name}"))
        };
        Ok(Self {
            windows: [
                (node(WAITING)?, RoomNotice::Waiting),
                (node(LEAVE)?, RoomNotice::Leave),
                (node(DISCONNECTED)?, RoomNotice::Disconnected),
            ],
            waiting_text: node(WAITING_TEXT)?,
            countdown: node(COUNTDOWN)?,
            countdown_prefix: rows
                .iter()
                .find(|row| row_attr(row, "name") == Some(COUNTDOWN))
                .and_then(|row| row_attr(row, "text"))
                .ok_or("Missing countdown text")?
                .to_owned(),
            leave_ok: node(LEAVE_OK)?,
            leave_cancel: node(LEAVE_CANCEL)?,
            disconnect_ok: node(DISCONNECTED_OK)?,
        })
    }

    pub(in crate::host::hud) fn node(&self, action: RoomNoticeAction) -> u32 {
        match action {
            RoomNoticeAction::ConfirmLeave => self.leave_ok,
            RoomNoticeAction::CancelLeave => self.leave_cancel,
            RoomNoticeAction::AcknowledgeDisconnect => self.disconnect_ok,
        }
    }

    pub(in crate::host::hud) fn action(
        &self,
        notice: RoomNotice,
        hit: u32,
    ) -> Option<RoomNoticeAction> {
        use RoomNoticeAction::*;
        match notice {
            RoomNotice::Leave if hit == self.leave_ok => Some(ConfirmLeave),
            RoomNotice::Leave if hit == self.leave_cancel => Some(CancelLeave),
            RoomNotice::Disconnected if hit == self.disconnect_ok => Some(AcknowledgeDisconnect),
            _ => None,
        }
    }

    pub(super) fn patch(
        &self,
        notice: Option<RoomNotice>,
        layout: &DisplayLayout,
        pending: &mut HashMap<(u32, &'static str), String>,
    ) {
        let countdown = if let Some(RoomNotice::WaitingForDrivers(seconds)) = notice {
            let text = format!("{} {seconds}", self.countdown_prefix);
            for field in ["text", "displayText", "layoutText"] {
                pending.insert((self.countdown, field), text.clone());
            }
            true
        } else {
            false
        };
        pending.insert((self.waiting_text, "visible"), (!countdown).to_string());
        pending.insert((self.countdown, "visible"), countdown.to_string());
        let notice = if countdown {
            Some(RoomNotice::Waiting)
        } else {
            notice
        };
        for (node, kind) in self.windows {
            pending.insert((node, "visible"), (notice == Some(kind)).to_string());
            if notice == Some(kind) {
                pending.insert((node, "windowRect"), canvas_rect(layout));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_notice_visibility_only_shows_the_selected_window() {
        let notices = [
            RoomNotice::Waiting,
            RoomNotice::Leave,
            RoomNotice::Disconnected,
        ];
        let bindings = Bindings {
            windows: [(1, notices[0]), (2, notices[1]), (3, notices[2])],
            waiting_text: 7,
            countdown: 8,
            countdown_prefix: "Waiting".into(),
            leave_ok: 4,
            leave_cancel: 5,
            disconnect_ok: 6,
        };
        for active in [
            None,
            Some(notices[0]),
            Some(notices[1]),
            Some(notices[2]),
            None,
        ] {
            let mut pending = HashMap::new();
            let layout = DisplayLayout::from_metrics([960, 600], 1., [800., 600.], true);
            bindings.patch(active, &layout, &mut pending);
            assert_eq!(pending.len(), 5 + usize::from(active.is_some()));
            for (node, kind) in bindings.windows {
                if active == Some(kind) {
                    assert_eq!(pending[&(node, "windowRect")], "0 0 960 600");
                }
                assert_eq!(
                    pending[&(node, "visible")],
                    (active == Some(kind)).to_string()
                );
            }
        }
        let mut pending = HashMap::new();
        let layout = DisplayLayout::from_metrics([960, 600], 1., [800., 600.], true);
        bindings.patch(
            Some(RoomNotice::WaitingForDrivers(27)),
            &layout,
            &mut pending,
        );
        assert_eq!(pending[&(1, "visible")], "true");
        assert_eq!(pending[&(7, "visible")], "false");
        assert_eq!(pending[&(8, "visible")], "true");
        assert_eq!(pending[&(8, "text")], "Waiting 27");
        bindings.patch(Some(RoomNotice::Leave), &layout, &mut pending);
        assert_eq!(pending[&(8, "visible")], "false");
        assert_eq!(bindings.action(RoomNotice::Waiting, 4), None);
        assert_eq!(bindings.action(RoomNotice::Disconnected, 5), None);
        assert_eq!(
            bindings.action(RoomNotice::Leave, 5),
            Some(RoomNoticeAction::CancelLeave)
        );
        assert_eq!(
            bindings.action(RoomNotice::Disconnected, 6),
            Some(RoomNoticeAction::AcknowledgeDisconnect)
        );
    }

    #[test]
    #[ignore = "requires the original P3563 Data directory"]
    fn p3563_room_notice_templates_preserve_original_layout_and_text() -> Result<(), String> {
        let data = std::env::var_os("OPENKART_TEST_P3563_DATA").ok_or("Missing P3563 Data")?;
        let mut client = Client::open_with_region(data.as_ref(), crate::Region::Cn)?;
        let [mut waiting, mut leave, mut disconnected] = windows(&mut client)?;
        assert_eq!(xml_attr(&waiting, "windowRect"), Some("fullscreen"));
        assert_eq!(xml_attr(&leave, "windowRect"), Some("fullscreen"));
        assert_eq!(xml_attr(&disconnected, "windowRect"), Some("fullscreen"));
        let label = find_xml_mut(&mut waiting, WAITING_TEXT).unwrap();
        assert_eq!(xml_attr(label, "leftTopWH"), Some("800 0 150 50"));
        assert_eq!(xml_attr(label, "text"), Some("游戏正在准备中…"));
        for (window, id, field, value) in [
            (&mut waiting, COUNTDOWN, "text", "等待其他车手"),
            (&mut leave, LEAVE_CAPTION, "caption", "提示"),
            (
                &mut disconnected,
                DISCONNECTED_CAPTION,
                "caption",
                "通信出错",
            ),
        ] {
            assert_eq!(
                xml_attr(find_xml_mut(window, id).unwrap(), field),
                Some(value)
            );
        }
        for (id, field, value) in [
            ("iconPanel", "texture", "대화상자경고"),
            (LEAVE_OK, "adjust", "-75 0"),
            (LEAVE_OK, "frame", "DefaultFocusedButton"),
            (LEAVE_CANCEL, "adjust", "75 0"),
            ("errorButton", "visible", "false"),
        ] {
            assert_eq!(
                xml_attr(find_xml_mut(&mut leave, id).unwrap(), field),
                Some(value)
            );
        }
        let label = find_xml_mut(&mut leave, LEAVE_TEXT).unwrap();
        assert_eq!(xml_attr(label, "text"), Some("确定要离开队友退出房间吗"));
        let cancel = find_xml_mut(&mut leave, LEAVE_CANCEL).unwrap();
        assert_eq!(xml_attr(cancel, "text"), Some("取消"));
        let label = find_xml_mut(&mut disconnected, DISCONNECTED_TEXT).unwrap();
        assert_eq!(xml_attr(label, "text"), Some("与服务器断开连接"));
        let cancel = find_xml_mut(&mut disconnected, "cancelButton").unwrap();
        assert_eq!(xml_attr(cancel, "visible"), Some("false"));
        Ok(())
    }
}
