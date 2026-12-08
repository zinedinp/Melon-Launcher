//! What a WASM plugin says about itself without running it: the Pumpkin API it imports and the
//! market's `pumpkin.metadata` section.

use serde::Deserialize;

/// The custom section the Pumpkin market signs into its downloads.
const MARKET_SECTION: &str = "pumpkin.metadata";
/// The interface every plugin exports, followed by its API version.
const METADATA_INTERFACE: &[u8] = b"pumpkin:plugin/metadata@";

/// The market's section. `license_key` and the buyer are left out on purpose: never shown or
/// exported.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Market {
    #[serde(default)]
    pub plugin_id: i64,
    pub plugin_name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub api_version: Option<String>,
    #[serde(default)]
    pub dev_name: String,
    #[serde(default)]
    pub is_paid: bool,
}

/// What [`read`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// The Pumpkin plugin API (`0.1.0`).
    pub api: Option<String>,
    pub market: Option<Market>,
}

/// Reads a module or component; `None` when it is no WASM binary.
pub fn read(bytes: &[u8]) -> Option<Info> {
    if bytes.get(..4)? != b"\0asm" {
        return None;
    }
    let mut info = Info {
        api: api_version(bytes),
        market: None,
    };
    let mut at = 8;
    while at < bytes.len() {
        let id = bytes[at];
        let Some((size, body)) = leb128(bytes, at + 1) else {
            break;
        };
        let end = body.saturating_add(size);
        let Some(section) = bytes.get(body..end) else {
            break;
        };
        if id == 0
            && let Some((name, data)) = custom(section)
            && name == MARKET_SECTION
        {
            info.market = serde_json::from_slice(data).ok();
        }
        at = end;
    }
    if info.api.is_none() {
        info.api = info.market.as_ref().and_then(|m| m.api_version.clone());
    }
    Some(info)
}

/// The version after the metadata interface's name: digits and dots only.
fn api_version(bytes: &[u8]) -> Option<String> {
    let at = bytes
        .windows(METADATA_INTERFACE.len())
        .position(|w| w == METADATA_INTERFACE)?;
    let rest = &bytes[at + METADATA_INTERFACE.len()..];
    let len = rest
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b'.')
        .count();
    let version = std::str::from_utf8(&rest[..len])
        .ok()?
        .trim_end_matches('.');
    (!version.is_empty()).then(|| version.to_owned())
}

/// A custom section's name and data.
fn custom(section: &[u8]) -> Option<(&str, &[u8])> {
    let (len, start) = leb128(section, 0)?;
    let end = start.checked_add(len)?;
    let name = std::str::from_utf8(section.get(start..end)?).ok()?;
    Some((name, &section[end..]))
}

/// An unsigned LEB128 number at `at`, and where the bytes after it start.
fn leb128(bytes: &[u8], mut at: usize) -> Option<(usize, usize)> {
    let mut value = 0usize;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(at)?;
        at += 1;
        value |= usize::from(byte & 0x7f).checked_shl(shift)?;
        if byte < 0x80 {
            return Some((value, at));
        }
        shift += 7;
        if shift > 35 {
            return None;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A component header, a custom section `name` holding `data`, and `extra` raw bytes.
    pub fn component(name: &str, data: &[u8], extra: &[u8]) -> Vec<u8> {
        let mut section = vec![name.len() as u8];
        section.extend_from_slice(name.as_bytes());
        section.extend_from_slice(data);
        let mut bytes = b"\0asm\x0d\x00\x01\x00".to_vec();
        bytes.push(0);
        let mut size = section.len();
        loop {
            let low = (size & 0x7f) as u8;
            size >>= 7;
            if size == 0 {
                bytes.push(low);
                break;
            }
            bytes.push(low | 0x80);
        }
        bytes.extend_from_slice(&section);
        bytes.extend_from_slice(extra);
        bytes
    }

    #[test]
    fn the_market_section_and_the_api_are_read() {
        let json = br#"{"plugin_id":15,"plugin_name":"VEssentials","version":"1.2.7","dev_name":"vyPal","is_paid":false,"license_key":"secret"}"#;
        let mut padded = json.to_vec();
        padded.extend(std::iter::repeat_n(b' ', 200));
        let bytes = component(MARKET_SECTION, &padded, b"");
        let info = read(&bytes).unwrap();
        let market = info.market.unwrap();
        assert_eq!(
            (market.plugin_name.as_str(), market.version.as_str()),
            ("VEssentials", "1.2.7")
        );
        assert!(!market.is_paid);
        assert_eq!(info.api, None);
        let named = component(
            "component-name",
            b"pumpkin:plugin/metadata@0.1.0-shim-component",
            b"",
        );
        assert_eq!(read(&named).unwrap().api.as_deref(), Some("0.1.0"));
        assert_eq!(read(b"not wasm"), None);
    }

    #[test]
    fn a_cut_off_section_ends_the_walk() {
        let mut bytes = component("x", b"abc", b"");
        bytes.truncate(bytes.len() - 1);
        assert_eq!(read(&bytes), Some(Info::default()));
    }
}
