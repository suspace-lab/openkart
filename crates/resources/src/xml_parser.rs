use crate::{decode_utf16, is_unicode_space, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;

struct XmlParser<'a> {
    retain_child: &'a dyn Fn(&Value) -> bool,
    names_2009: bool,
    source: &'a str,
    position: usize,
}

impl<'a> XmlParser<'a> {
    fn rest(&self) -> &str {
        &self.source[self.position..]
    }
    fn take(&mut self, text: &str) -> bool {
        if self.rest().starts_with(text) {
            self.position += text.len();
            true
        } else {
            false
        }
    }
    fn expect(&mut self, text: &str) -> Result<()> {
        if self.take(text) {
            Ok(())
        } else {
            Err(format!("XML expects {text} at {}", self.position))
        }
    }
    fn whitespace(&mut self) {
        while let Some(c) = self.rest().chars().next() {
            if !is_unicode_space(c) {
                break;
            }
            self.position += c.len_utf8()
        }
    }
    fn misc(&mut self) -> Result<()> {
        loop {
            self.whitespace();
            if !self.take("<!--") {
                return Ok(());
            }
            let n = self.rest().find("-->").ok_or("unclosed XML comment")?;
            if self.rest()[..n].contains("--") {
                return Err("XML comment contains --".into());
            }
            self.position += n + 3
        }
    }
    fn name(&mut self) -> Result<&'a str> {
        let mut chars = self.rest().char_indices();
        let (_, first) = chars.next().ok_or("missing XML name")?;
        if !(if self.names_2009 {
            xml2009_name_start(first)
        } else {
            first.is_ascii_alphabetic() || first == '_'
        }) {
            return Err("invalid XML name".into());
        }
        let mut size = first.len_utf8();
        for (i, c) in chars {
            if !(if self.names_2009 {
                xml2009_name_start(c)
                    || c.is_ascii_digit()
                    || ".-".contains(c)
                    || matches!(c as u32,0xb7|0x300..=0x36f|0x203f..=0x2040)
            } else {
                c.is_ascii_alphanumeric() || "_.:-".contains(c)
            }) {
                break;
            }
            size = i + c.len_utf8()
        }
        let out = &self.source[self.position..self.position + size];
        self.position += size;
        Ok(out)
    }
    fn element(&mut self, depth: usize) -> Result<Value> {
        if depth > 128 {
            return Err("XML depth limit".into());
        }
        self.expect("<")?;
        let name = self.name()?;
        let mut attrs = Vec::new();
        let mut names = BTreeSet::new();
        loop {
            self.whitespace();
            if self.take("/>") {
                return Ok(element_value(name, attrs, Vec::new(), String::new()));
            }
            if self.take(">") {
                break;
            }
            let key = self.name()?;
            if !names.insert(key) {
                return Err("duplicate XML attribute".into());
            }
            self.whitespace();
            self.expect("=")?;
            self.whitespace();
            let quote = self.rest().chars().next().ok_or("missing XML quote")?;
            if quote != '\'' && quote != '"' {
                return Err("invalid XML quote".into());
            }
            self.position += 1;
            let n = self.rest().find(quote).ok_or("unclosed XML attribute")?;
            let text = xml_entities(&self.rest()[..n])?;
            self.position += n + 1;
            attrs.push(Value::Object(
                [("name".into(), key.into()), ("value".into(), text.into())]
                    .into_iter()
                    .collect(),
            ))
        }
        let mut children = Vec::new();
        let mut text = String::new();
        let close = format!("</{name}");
        loop {
            if self.take(&close) {
                self.whitespace();
                self.expect(">")?;
                return Ok(element_value(name, attrs, children, xml_entities(&text)?));
            }
            if self.take("<!--") {
                let n = self.rest().find("-->").ok_or("unclosed XML comment")?;
                self.position += n + 3;
                continue;
            }
            if self.rest().starts_with('<') {
                let child = self.element(depth + 1)?;
                if depth != 0 || (self.retain_child)(&child) {
                    children.push(child);
                }
                continue;
            }
            if self.rest().is_empty() {
                return Err(format!("missing closing XML element {name}"));
            }
            let n = self.rest().find('<').unwrap_or(self.rest().len());
            text.push_str(&self.rest()[..n]);
            self.position += n
        }
    }
}

// Move parsed children into their parent. Serializing them at every level
// would rebuild each subtree once per ancestor.
fn element_value(name: &str, attrs: Vec<Value>, children: Vec<Value>, text: String) -> Value {
    Value::Object(
        [
            ("name".into(), name.into()),
            ("attributes".into(), Value::Array(attrs)),
            ("children".into(), Value::Array(children)),
            ("text".into(), text.into()),
        ]
        .into_iter()
        .collect(),
    )
}

fn xml_entities(text: &str) -> Result<String> {
    let mut out = String::new();
    let mut offset = 0;
    while let Some(i) = text[offset..].find('&') {
        let start = offset + i;
        out.push_str(&text[offset..start]);
        let Some(end) = text[start..].find(';').map(|n| start + n) else {
            out.push_str(&text[start..]);
            return Ok(out);
        };
        let name = &text[start + 1..end];
        let known = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "apos" => Some('\''),
            "quot" => Some('"'),
            _ => None,
        };
        if let Some(c) = known {
            out.push(c);
            offset = end + 1;
            continue;
        }
        let numeric = if let Some(h) = name.strip_prefix("#x") {
            if !h.is_empty() && h.chars().all(|x| x.is_ascii_hexdigit()) {
                Some(u32::from_str_radix(h, 16))
            } else {
                None
            }
        } else if let Some(d) = name.strip_prefix('#') {
            if !d.is_empty() && d.chars().all(|x| x.is_ascii_digit()) {
                Some(d.parse::<u32>())
            } else {
                None
            }
        } else {
            None
        };
        if let Some(n) = numeric {
            let n = n.map_err(|_| "XML numeric entity overflow")?;
            out.push(char::from_u32(n).ok_or("invalid XML numeric entity")?);
            offset = end + 1
        } else {
            out.push('&');
            offset = start + 1
        }
    }
    out.push_str(&text[offset..]);
    Ok(out)
}

fn declaration_attribute(source: &str, name: &str, wanted: &str, ignore_case: bool) -> bool {
    let mut at = 0;
    while let Some(i) = source[at..].find(name) {
        let start = at + i;
        at = start + name.len();
        if start > 0
            && (source.as_bytes()[start - 1].is_ascii_alphanumeric()
                || source.as_bytes()[start - 1] == b'_')
        {
            continue;
        }
        let rest = source[at..].trim_start_matches(is_unicode_space);
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start_matches(is_unicode_space);
        let Some(quote) = rest.chars().next() else {
            continue;
        };
        if quote != '\'' && quote != '"' {
            continue;
        }
        let rest = &rest[1..];
        let Some(end) = rest.find(quote) else {
            continue;
        };
        if if ignore_case {
            rest[..end].eq_ignore_ascii_case(wanted)
        } else {
            &rest[..end] == wanted
        } {
            return true;
        }
    }
    false
}

fn xml2009_name_start(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c as u32,0x5f|0x3a|0xc0..=0xd6|0xd8..=0xf6|0xf8..=0x2ff|0x370..=0x37d|0x37f..=0x1fff|0x200c..=0x200d|0x2070..=0x218f|0x2c00..=0x2fef|0x3001..=0xd7ff|0xf900..=0xfdcf|0xfdf0..=0xfffd|0x10000..=0xeffff)
}

pub fn text_xml(bytes: &[u8]) -> Result<Value> {
    text_xml_mode(bytes, false)
}

pub fn text_xml_mode(bytes: &[u8], names_2009: bool) -> Result<Value> {
    let root = text_xml_root(bytes, names_2009)?;
    let mut document = json!({"sourceBytes":{"$bytes":bytes}});
    document["root"] = root;
    Ok(document)
}

/// Parse UTF-16LE XML without materializing a JSON copy of its source bytes.
pub fn text_xml_root(bytes: &[u8], names_2009: bool) -> Result<Value> {
    text_xml_filtered(bytes, names_2009, &|_| true)
}

/// Parse and validate the entire document while retaining only selected
/// direct children. Rejected rows are freed before reading the next one.
pub fn text_xml_filtered(
    bytes: &[u8],
    names_2009: bool,
    retain_child: &dyn Fn(&Value) -> bool,
) -> Result<Value> {
    if !bytes.starts_with(&[255, 254]) {
        return Err("XML requires UTF-16LE BOM".into());
    }
    if bytes.len() % 2 != 0 {
        return Err("invalid XML UTF-16LE".into());
    }
    let units = bytes[2..]
        .chunks_exact(2)
        .map(|x| u16::from_le_bytes([x[0], x[1]]))
        .collect::<Vec<_>>();
    let source = decode_utf16(&units)?;
    // Some archive XML files start with a BOM, CRLF, and declaration. Drop that
    // leading CRLF before parsing while preserving the raw archive bytes.
    let document_source = source
        .strip_prefix("\r\n")
        .filter(|rest| rest.starts_with("<?xml"))
        .unwrap_or(&source);
    xml_document_filtered(document_source, names_2009, retain_child)
}

fn archive_xml_document(bytes: &[u8], names_2009: bool) -> Result<Value> {
    if bytes.starts_with(&[255, 254]) {
        text_xml_root(bytes, names_2009)
    } else {
        let source = std::str::from_utf8(bytes).map_err(|_| "Invalid archive XML UTF-8")?;
        xml_document(source, names_2009)
    }
}

pub fn text_archive_xml(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > 128 * 1024 {
        return Err("Archive XML exceeds size limit".into());
    }
    // Some regional content and promotion tables declare UTF-16 while encoded as UTF-8.
    archive_xml_document(bytes, false)
}

pub fn text_shop_xml(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Shop XML exceeds size limit".into());
    }
    // Some regional item lists are multi-megabyte and declare UTF-16 in UTF-8.
    let root = archive_xml_document(bytes, true)?;
    if root["name"] != "itemList" {
        return Err("Invalid shop XML root".into());
    }
    Ok(root)
}

pub fn text_content_config(bytes: &[u8]) -> Result<Value> {
    let root = text_archive_xml(bytes)?;
    if root["name"] != "contentList" {
        return Err("Invalid content config root".into());
    }
    Ok(root)
}

pub fn xml_document(source: &str, names_2009: bool) -> Result<Value> {
    xml_document_filtered(source, names_2009, &|_| true)
}

fn xml_document_filtered(
    source: &str,
    names_2009: bool,
    retain_child: &dyn Fn(&Value) -> bool,
) -> Result<Value> {
    let mut p = XmlParser {
        retain_child,
        names_2009,
        source,
        position: 0,
    };
    if !names_2009 || p.rest().starts_with("<?xml") {
        p.expect("<?xml")?;
        let end = p.rest().find("?>").ok_or("unclosed XML declaration")?;
        let decl = &p.rest()[..end];
        if !declaration_attribute(decl, "version", "1.0", false)
            || !declaration_attribute(decl, "encoding", "UTF-16", true)
        {
            return Err("XML declaration must be version 1.0 / UTF-16".into());
        }
        p.position += end + 2;
    }
    p.misc()?;
    let root = p.element(0)?;
    p.misc()?;
    if !p.rest().is_empty() {
        return Err("trailing XML content".into());
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_children_keep_subtrees_order_and_validation() {
        let encode = |body: &str| {
            format!("\u{feff}<?xml version='1.0' encoding='UTF-16'?><items>{body}</items>")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let keep = |row: &Value| row["name"] == "keep";
        let bytes = encode("<keep><nested/></keep><other/><keep id='2'/>");
        let mut reference = text_xml_root(&bytes, false).unwrap();
        reference["children"].as_array_mut().unwrap().retain(keep);
        assert_eq!(text_xml_filtered(&bytes, false, &keep).unwrap(), reference);
        assert!(text_xml_filtered(&encode("<other id='1' id='2'/>"), false, &keep).is_err());
    }

    #[test]
    fn utf16_archive_xml_reads_declarations_after_the_original_leading_crlf() {
        let source =
            "\u{feff}\r\n<?xml version='1.0' encoding='UTF-16'?><BodyParam DragFactor='-0.09'/>";
        let bytes: Vec<u8> = source.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let document = text_xml(&bytes).unwrap();
        assert_eq!(document["root"]["name"], "BodyParam");
        assert_eq!(document["root"]["attributes"][0]["value"], "-0.09");
        assert_eq!(document["sourceBytes"]["$bytes"], json!(bytes));
    }

    #[test]
    fn root_only_preserves_nested_nodes_mixed_text_and_mode_validation() {
        let xml = "\u{feff}<?xml version='1.0' encoding='UTF-16'?><a id='&amp;'>前<b/>后&#33;</a>";
        let bytes: Vec<_> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let root = text_xml_root(&bytes, false).unwrap();
        assert_eq!(
            root,
            json!({
                "name":"a", "attributes":[{"name":"id","value":"&"}], "text":"前后!",
                "children":[{"name":"b","attributes":[],"children":[],"text":""}]
            })
        );
        assert_eq!(text_xml(&bytes).unwrap()["root"], root);
        let regional: Vec<_> = "\u{feff}<名字/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(text_xml_root(&regional, false).is_err());
        assert_eq!(text_xml_root(&regional, true).unwrap()["name"], "名字");
        assert!(text_xml_root(&bytes[1..], false).is_err());
    }

    #[test]
    fn utf8_shop_list_can_exceed_the_small_archive_xml_limit() {
        let source = format!(
            "<?xml version='1.0' encoding='UTF-16'?><itemList><!--{}--><item itemEffect='boost'/></itemList>",
            "x".repeat(128 * 1024)
        );
        assert!(text_archive_xml(source.as_bytes()).is_err());
        let list = text_shop_xml(source.as_bytes()).unwrap();
        assert_eq!(list["children"][0]["attributes"][0]["value"], "boost");
        assert!(text_shop_xml(b"<contentList/>").is_err());
    }
}
