//! GGUF header metadata reader: publisher (and name) without loading the model.
//!
//! The GGUF spec puts a key-value metadata table at the very start of the
//! file, so reading `general.author` / `general.organization` is a small
//! bounded read — no mmap of the weights. Spec: magic `GGUF`, u32 version,
//! u64 tensor count, u64 metadata kv count, then kv pairs (string key,
//! typed value; strings are u64-length-prefixed, arrays carry an element
//! type and a u64 count).

use std::path::Path;

/// How far into the file the metadata may live before we give up.
const SCAN_LIMIT: usize = 256 * 1024;

/// Publisher of a GGUF model: `general.author`, falling back to
/// `general.organization`. None for non-GGUF files or unreadable metadata.
pub fn read_publisher(path: &Path) -> Option<String> {
    let metadata = read_metadata(path)?;
    metadata
        .author
        .or(metadata.organization)
        .filter(|value| !value.trim().is_empty())
}

struct GgufMetadata {
    author: Option<String>,
    organization: Option<String>,
}

fn read_metadata(path: &Path) -> Option<GgufMetadata> {
    let mut file = std::fs::File::open(path).ok()?;
    use std::io::Read;
    let mut buffer = vec![0_u8; SCAN_LIMIT];
    let read = file.read(&mut buffer).ok()?;
    let buffer = &buffer[..read];
    let mut cursor = Cursor::new(buffer);
    if cursor.take(4)? != *b"GGUF" {
        return None;
    }
    let _version = cursor.u32()?;
    let _tensor_count = cursor.u64()?;
    let kv_count = cursor.u64()?;
    // A corrupt count must not make us wander past the buffer.
    let kv_count = kv_count.min(1_000_000);
    let mut metadata = GgufMetadata {
        author: None,
        organization: None,
    };
    for _ in 0..kv_count {
        let key = cursor.string()?;
        let value_type = cursor.u32()?;
        if key == "general.author" && metadata.author.is_none() {
            metadata.author = cursor.string_value(value_type);
        } else if key == "general.organization" && metadata.organization.is_none() {
            metadata.organization = cursor.string_value(value_type);
        } else {
            cursor.skip_value(value_type)?;
        }
    }
    Some(metadata)
}

/// Little-endian byte cursor over the header buffer.
struct Cursor<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let slice = self.bytes.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn string(&mut self) -> Option<String> {
        let len = usize::try_from(self.u64()?).ok()?;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    /// A value only when it is a string type; the cursor advances either way.
    fn string_value(&mut self, value_type: u32) -> Option<String> {
        if value_type == 8 {
            self.string()
        } else {
            None
        }
    }

    fn skip_value(&mut self, value_type: u32) -> Option<()> {
        match value_type {
            0 | 1 | 7 => self.take(1).map(|_| ()),
            2 | 3 => self.take(2).map(|_| ()),
            4..=6 => self.take(4).map(|_| ()),
            10..=12 => self.take(8).map(|_| ()),
            8 => self.string().map(|_| ()),
            9 => {
                let element_type = self.u32()?;
                let count = self.u64()?;
                for _ in 0..count {
                    self.skip_value(element_type)?;
                }
                Some(())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(version: u32, kv: &[(&str, u32, &[u8])]) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&0_u64.to_le_bytes()); // tensor count
        bytes.extend_from_slice(&(kv.len() as u64).to_le_bytes());
        for (key, value_type, value) in kv {
            bytes.extend_from_slice(&(key.len() as u64).to_le_bytes());
            bytes.extend_from_slice(key.as_bytes());
            bytes.extend_from_slice(&value_type.to_le_bytes());
            bytes.extend_from_slice(value);
        }
        bytes
    }

    fn gguf_string(value: &str) -> Vec<u8> {
        let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
        bytes.extend_from_slice(value.as_bytes());
        bytes
    }

    #[test]
    fn reads_author_and_organization() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("tessari-gguf-meta-{}.gguf", std::process::id()));
        let bytes = header(
            3,
            &[
                ("general.architecture", 8, &gguf_string("qwen3moe")),
                ("general.author", 8, &gguf_string("ISTA-DASLab and Unsloth")),
                ("general.organization", 8, &gguf_string("Unsloth")),
            ],
        );
        std::fs::write(&dir, bytes).unwrap();
        assert_eq!(
            read_publisher(&dir),
            Some("ISTA-DASLab and Unsloth".to_string())
        );
        std::fs::remove_file(&dir).unwrap();
    }

    #[test]
    fn falls_back_to_organization_and_skips_arrays() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("tessari-gguf-org-{}.gguf", std::process::id()));
        // An array value (type 9) of strings must be skipped correctly.
        let mut array_value = 8_u32.to_le_bytes().to_vec(); // element type: string
        array_value.extend_from_slice(&2_u64.to_le_bytes()); // count
        array_value.extend_from_slice(&gguf_string("a"));
        array_value.extend_from_slice(&gguf_string("b"));
        let bytes = header(
            3,
            &[
                ("tokenizer.ggml.tokens", 9, &array_value),
                ("general.organization", 8, &gguf_string("Moonshot AI")),
            ],
        );
        std::fs::write(&dir, bytes).unwrap();
        assert_eq!(read_publisher(&dir), Some("Moonshot AI".to_string()));
        std::fs::remove_file(&dir).unwrap();
    }

    #[test]
    fn refuses_non_gguf() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("tessari-gguf-nope-{}.bin", std::process::id()));
        std::fs::write(&dir, b"not a gguf").unwrap();
        assert_eq!(read_publisher(&dir), None);
        std::fs::remove_file(&dir).unwrap();
    }
}
