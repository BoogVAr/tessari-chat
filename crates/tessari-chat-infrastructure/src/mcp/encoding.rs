//! Pure Base64 / Base64url and MCP header value sentinel encoding.

use super::error::{McpError, McpResult};

const STD_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

const B64_ERROR: &str = "invalid base64 string";

fn encode_with(data: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3).saturating_mul(4));
    for chunk in data.chunks(3) {
        let b0 = usize::from(chunk[0]);
        let b1 = usize::from(*chunk.get(1).unwrap_or(&0));
        let b2 = usize::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        let i0 = (triple >> 18) & 0x3F;
        let i1 = (triple >> 12) & 0x3F;
        let i2 = (triple >> 6) & 0x3F;
        let i3 = triple & 0x3F;
        out.push(char::from(alphabet[i0]));
        out.push(char::from(alphabet[i1]));
        if chunk.len() > 1 {
            out.push(char::from(alphabet[i2]));
        } else if pad {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(char::from(alphabet[i3]));
        } else if pad {
            out.push('=');
        }
    }
    out
}

/// Standard Base64 with `=` padding.
pub fn base64_encode(data: &[u8]) -> String {
    encode_with(data, STD_ALPHABET, true)
}

/// URL-safe Base64 without `=` padding (RFC 7636 form).
pub fn base64url_nopad(data: &[u8]) -> String {
    encode_with(data, URL_ALPHABET, false)
}

fn decode_val(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some(u32::from(byte - b'A')),
        b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn byte_from_u32(v: u32) -> McpResult<u8> {
    u8::try_from(v).map_err(|_| McpError::InvalidParameter {
        reason: B64_ERROR.to_string(),
    })
}

/// Strict standard Base64 decode (validates alphabet, length and padding position).
pub fn base64_decode(text: &str) -> McpResult<Vec<u8>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(4) {
        return Err(McpError::InvalidParameter {
            reason: B64_ERROR.to_string(),
        });
    }
    let groups = b.len() / 4;
    let mut out = Vec::with_capacity(groups.saturating_mul(3));
    for (g_idx, group) in b.as_chunks::<4>().0.iter().enumerate() {
        let last = g_idx + 1 == groups;
        let c0 = group[0];
        let c1 = group[1];
        let c2 = group[2];
        let c3 = group[3];
        if c0 == b'=' || c1 == b'=' {
            return Err(McpError::InvalidParameter {
                reason: B64_ERROR.to_string(),
            });
        }
        let v0 = decode_val(c0).ok_or_else(|| McpError::InvalidParameter {
            reason: B64_ERROR.to_string(),
        })?;
        let v1 = decode_val(c1).ok_or_else(|| McpError::InvalidParameter {
            reason: B64_ERROR.to_string(),
        })?;
        if c2 == b'=' {
            if c3 != b'=' || !last {
                return Err(McpError::InvalidParameter {
                    reason: B64_ERROR.to_string(),
                });
            }
            out.push(byte_from_u32((v0 << 2) | (v1 >> 4))?);
            continue;
        }
        let v2 = decode_val(c2).ok_or_else(|| McpError::InvalidParameter {
            reason: B64_ERROR.to_string(),
        })?;
        if c3 == b'=' {
            if !last {
                return Err(McpError::InvalidParameter {
                    reason: B64_ERROR.to_string(),
                });
            }
            let n = (v0 << 10) | (v1 << 4) | (v2 >> 2);
            out.push(byte_from_u32(n >> 8)?);
            out.push(byte_from_u32(n & 0xFF)?);
            continue;
        }
        let v3 = decode_val(c3).ok_or_else(|| McpError::InvalidParameter {
            reason: B64_ERROR.to_string(),
        })?;
        let n = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(byte_from_u32(n >> 16)?);
        out.push(byte_from_u32((n >> 8) & 0xFF)?);
        out.push(byte_from_u32(n & 0xFF)?);
    }
    Ok(out)
}

const SENTINEL_PREFIX: &str = "=?base64?";
const SENTINEL_SUFFIX: &str = "?=";

fn is_plain_safe_header_value(value: &str) -> bool {
    if value.starts_with(SENTINEL_PREFIX) && value.ends_with(SENTINEL_SUFFIX) {
        return false;
    }
    let bytes = value.as_bytes();
    if let (Some(&first), Some(&last)) = (bytes.first(), bytes.last()) {
        if first == b' ' || first == b'\t' || last == b' ' || last == b'\t' {
            return false;
        }
    }
    bytes
        .iter()
        .all(|&b| b == b'\t' || (0x20..=0x7e).contains(&b))
}

/// Encodes an HTTP header value per MCP Value Encoding rules (plain or `=?base64?...?=`).
pub fn encode_header_value(value: &str) -> String {
    if is_plain_safe_header_value(value) {
        return value.to_string();
    }
    format!(
        "{SENTINEL_PREFIX}{}{SENTINEL_SUFFIX}",
        base64_encode(value.as_bytes())
    )
}

/// Decodes a header value with case-sensitive `=?base64?` and `?=` sentinel markers.
pub fn decode_header_value(value: &str) -> McpResult<String> {
    if value.starts_with(SENTINEL_PREFIX) && value.ends_with(SENTINEL_SUFFIX) {
        let inner = value
            .get(SENTINEL_PREFIX.len()..value.len().saturating_sub(SENTINEL_SUFFIX.len()))
            .ok_or_else(|| McpError::InvalidParameter {
                reason: "header value sentinel length overlap".to_string(),
            })?;
        let bytes = base64_decode(inner)?;
        String::from_utf8(bytes).map_err(|_| McpError::InvalidParameter {
            reason: "decoded header value is not valid UTF-8".to_string(),
        })
    } else {
        Ok(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_header_value_overlapping_sentinel_refused_without_panic() {
        let res = decode_header_value("=?base64?=");
        assert!(
            matches!(res, Err(McpError::InvalidParameter { .. })),
            "expected InvalidParameter on overlapping sentinel, got {res:?}"
        );
        let plain = decode_header_value("=?base64?").expect("prefix alone without suffix is plain");
        assert_eq!(plain, "=?base64?");
    }

    #[test]
    fn header_value_roundtrip_preserves_exact_content() {
        let original = "hello \u{00fc}mlaut 123!";
        let encoded = encode_header_value(original);
        assert_ne!(
            encoded, original,
            "control: non-ASCII input must use base64 sentinel wrapper"
        );
        assert_eq!(decode_header_value(&encoded).expect("decode"), original);
        assert_eq!(
            decode_header_value(&encode_header_value("plain-ascii-1")).expect("ascii roundtrip"),
            "plain-ascii-1"
        );
    }
}
