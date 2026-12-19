use crate::{ResourceFloat, Result};
use serde_json::{json, Value};

pub fn decode_utf16(units: &[u16]) -> Result<String> {
    let mut text = String::from_utf16(units).map_err(|_| "resource contains invalid UTF-16LE")?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

pub struct Reader<'a> {
    bytes: &'a [u8],
    pub position: usize,
    string_limit: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], string_limit: usize) -> Self {
        Self {
            bytes,
            position: 0,
            string_limit,
        }
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .position
            .checked_add(n)
            .ok_or("resource length overflow")?;
        let value = self
            .bytes
            .get(self.position..end)
            .ok_or_else(|| format!("resource truncated at 0x{:x}", self.position))?;
        self.position = end;
        Ok(value)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub(crate) fn u32_words<const N: usize>(&mut self) -> Result<[u32; N]> {
        let mut words = [0; N];
        for word in &mut words {
            *word = self.u32()?;
        }
        Ok(words)
    }
    pub fn f32(&mut self) -> Result<ResourceFloat> {
        Ok(ResourceFloat(self.u32()?))
    }
    pub fn count(&mut self, max: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        if n > max {
            Err(format!("resource count {n} exceeds {max}"))
        } else {
            Ok(n)
        }
    }
    pub fn string(&mut self) -> Result<String> {
        let n = self.count(self.string_limit)?;
        let units = self
            .take(n * 2)?
            .chunks_exact(2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]))
            .collect::<Vec<_>>();
        decode_utf16(&units)
    }
    pub fn vec2(&mut self) -> Result<Value> {
        Ok(json!([self.f32()?, self.f32()?]))
    }
    pub fn vec3(&mut self) -> Result<Value> {
        Ok(json!(self.vec3_words()?))
    }
    pub fn vec3_words(&mut self) -> Result<[ResourceFloat; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn bounds(&mut self) -> Result<Value> {
        Ok(json!({"min":self.vec3()?,"max":self.vec3()?}))
    }
    pub fn words(&mut self, n: usize) -> Result<Value> {
        Ok(Value::Array(
            (0..n)
                .map(|_| self.u32().map(Value::from))
                .collect::<Result<_>>()?,
        ))
    }
    pub fn floats(&mut self, n: usize) -> Result<Value> {
        Ok(Value::Array(
            (0..n)
                .map(|_| self.f32().map(Value::from))
                .collect::<Result<_>>()?,
        ))
    }
    pub fn vectors(&mut self, n: usize) -> Result<Value> {
        Ok(Value::Array(
            (0..n).map(|_| self.vec3()).collect::<Result<_>>()?,
        ))
    }
    pub fn triple(&mut self) -> Result<Value> {
        Ok(json!(self.triple_u16()?))
    }
    pub fn triple_u16(&mut self) -> Result<[u16; 3]> {
        Ok([self.u16()?, self.u16()?, self.u16()?])
    }
    pub fn bytes_value(&mut self, n: usize) -> Result<Value> {
        Ok(json!({"$bytes":self.take(n)?}))
    }
    pub fn finish(&self) -> Result<()> {
        if self.position == self.bytes.len() {
            Ok(())
        } else {
            Err(format!(
                "resource has {} trailing bytes",
                self.bytes.len() - self.position
            ))
        }
    }
}

#[derive(serde::Serialize)]
pub struct BinaryXml {
    pub attributes: Vec<BinaryXmlAttribute>,
    pub children: Vec<BinaryXml>,
    pub name: String,
    pub text: String,
}

impl BinaryXml {
    pub(crate) fn projection_height(&self, remaining_levels: usize) -> usize {
        if remaining_levels == 0 {
            return 1;
        }
        let attributes = if self.attributes.is_empty() { 1 } else { 3 };
        let children = self
            .children
            .iter()
            .map(|child| 2 + child.projection_height(remaining_levels - 1))
            .max()
            .unwrap_or(1);
        attributes.max(children)
    }
}

#[derive(serde::Serialize)]
pub struct BinaryXmlAttribute {
    pub name: String,
    pub value: String,
}

pub fn read_binary_xml(r: &mut Reader<'_>) -> Result<BinaryXml> {
    fn node(
        r: &mut Reader<'_>,
        depth: usize,
        nodes: &mut usize,
        attrs: &mut usize,
    ) -> Result<BinaryXml> {
        *nodes += 1;
        if depth > 128 || *nodes > 1_000_000 {
            return Err("binary XML depth/node limit".into());
        }
        let name = r.string()?;
        let text = r.string()?;
        let count = r.count(100_000)?;
        *attrs += count;
        if *attrs > 10_000_000 {
            return Err("binary XML attribute limit".into());
        }
        let attributes = (0..count)
            .map(|_| {
                Ok(BinaryXmlAttribute {
                    name: r.string()?,
                    value: r.string()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let count = r.count(1_000_000)?;
        let children = (0..count)
            .map(|_| node(r, depth + 1, nodes, attrs))
            .collect::<Result<Vec<_>>>()?;
        Ok(BinaryXml {
            attributes,
            children,
            name,
            text,
        })
    }
    node(r, 0, &mut 0, &mut 0)
}

pub fn binary_xml(r: &mut Reader<'_>) -> Result<Value> {
    Ok(json!(read_binary_xml(r)?))
}
