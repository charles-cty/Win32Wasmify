//! Read-only model data. Child offsets and interned strings permit direct
//! lookup in Wasm without constructing an object graph during startup.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;

const MAGIC: &[u8; 8] = b"W32MODEL";
const VERSION: u32 = 1;

struct Encoder<'a> {
    bytes: Vec<u8>,
    strings: BTreeMap<String, u32>,
    nodes: HashMap<&'a Value, u32>,
}

pub fn encode(value: &Value) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut strings = BTreeSet::new();
    collect_strings(value, &mut strings);
    let mut encoder = Encoder {
        bytes: vec![0; 28],
        strings: strings
            .into_iter()
            .enumerate()
            .map(|(index, text)| (text, index as u32))
            .collect(),
        nodes: HashMap::new(),
    };
    let table = encoder.position()?;
    encoder
        .bytes
        .resize(encoder.bytes.len() + encoder.strings.len() * 8, 0);
    for (index, text) in encoder
        .strings
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .iter()
        .enumerate()
    {
        let offset = encoder.position()?;
        encoder.bytes.extend_from_slice(text.as_bytes());
        encoder.patch(table as usize + index * 8, offset);
        encoder.patch(table as usize + index * 8 + 4, u32::try_from(text.len())?);
    }
    let node_start = encoder.position()?;
    let root = encoder.value(value)?;
    encoder.bytes[..8].copy_from_slice(MAGIC);
    encoder.patch(8, VERSION);
    encoder.patch(12, root);
    encoder.patch(16, table);
    encoder.patch(20, u32::try_from(encoder.strings.len())?);
    encoder.patch(24, node_start);
    Ok(encoder.bytes)
}

fn collect_strings(value: &Value, strings: &mut BTreeSet<String>) {
    match value {
        Value::String(text) => {
            strings.insert(text.clone());
        }
        Value::Number(number) if number.as_i64().is_none() => {
            strings.insert(number.to_string());
        }
        Value::Array(values) => {
            for value in values {
                collect_strings(value, strings);
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields {
                strings.insert(key.clone());
                collect_strings(value, strings);
            }
        }
        _ => {}
    }
}

impl<'a> Encoder<'a> {
    fn position(&self) -> Result<u32, std::num::TryFromIntError> {
        u32::try_from(self.bytes.len())
    }
    fn patch(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn word(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
    fn value(&mut self, value: &'a Value) -> Result<u32, Box<dyn std::error::Error>> {
        if let Some(offset) = self.nodes.get(value) {
            return Ok(*offset);
        }
        let mut children = Vec::new();
        match value {
            Value::Array(values) => {
                for value in values {
                    children.push(self.value(value)?);
                }
            }
            Value::Object(fields) => {
                let mut fields: Vec<_> = fields.iter().collect();
                fields.sort_by_key(|(key, _)| *key);
                for (key, value) in fields {
                    children.push(self.strings[key]);
                    children.push(self.value(value)?);
                }
            }
            _ => {}
        }
        let offset = self.position()?;
        match value {
            Value::Null => self.bytes.push(0),
            Value::Bool(false) => self.bytes.push(1),
            Value::Bool(true) => self.bytes.push(2),
            Value::Number(number) => {
                if let Some(number) = number.as_i64() {
                    self.bytes.push(3);
                    let mut encoded = ((number as u64) << 1) ^ ((number >> 63) as u64);
                    loop {
                        let low = (encoded & 127) as u8;
                        encoded >>= 7;
                        self.bytes.push(low | if encoded != 0 { 128 } else { 0 });
                        if encoded == 0 {
                            break;
                        }
                    }
                } else {
                    self.bytes.push(4);
                    self.word(self.strings[&number.to_string()]);
                }
            }
            Value::String(text) => {
                self.bytes.push(5);
                self.word(self.strings[text]);
            }
            Value::Array(children) => {
                self.bytes.push(6);
                self.word(u32::try_from(children.len())?);
            }
            Value::Object(fields) => {
                self.bytes.push(7);
                self.word(u32::try_from(fields.len())?);
            }
        }
        for child in children {
            self.word(child);
        }
        self.nodes.insert(value, offset);
        Ok(offset)
    }
}
