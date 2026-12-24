//! dsh `read_image` tool contract (PNG/JPEG/WebP/GIF header checks and image wire blocks).

use std::sync::{Mutex, OnceLock};

use std::path::PathBuf;

use serde_json::{json, Value};
use tessari_chat_core::engines::ToolSpec;

use super::args_validate::validate_tool_args;

const MAX_IMAGE_BYTES: u64 = 20_971_520;
const MAX_IMAGE_DIMENSION: u32 = 8_192;
const MAX_IMAGE_PIXELS: u64 = 64_000_000;
const MAX_CACHED_IMAGES: usize = 16;

const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const JPEG_SIG: [u8; 3] = [255, 216, 255];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRouteInfo {
    pub model_label: String,
    pub supports_images: bool,
}

pub fn read_image_tool_spec() -> ToolSpec {
    let fp = serde_json::to_string(&json!({
        "type": "string",
        "description": "Path to the image file, resolved by the filesystem backend."
    }))
    .unwrap_or_else(|_| "{}".to_string());
    ToolSpec {
        name: "read_image".to_string(),
        description: "Read a PNG/JPEG/WebP/GIF file and return the image itself. Large images are downscaled automatically; do not install image libraries or create thumbnails to inspect an image."
            .to_string(),
        parameters_json: super::contracts::schema(&[("file_path", fp)], &["file_path"]),
    }
}

fn node_extname(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(idx) if idx > 0 => name[idx..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn media_type_for_extension(ext: &str) -> Option<&'static str> {
    match ext {
        ".png" => Some("image/png"),
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".webp" => Some("image/webp"),
        ".gif" => Some("image/gif"),
        _ => None,
    }
}

fn sniff_image_media_type(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&PNG_SIG) {
        return Some("image/png");
    }
    if data.starts_with(&JPEG_SIG) {
        return Some("image/jpeg");
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

fn be_u16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn image_dimensions(data: &[u8], media_type: &str) -> Option<(u32, u32)> {
    let (w, h) = match media_type {
        "image/png" => {
            if data.len() < 24 || &data[12..16] != b"IHDR" {
                return None;
            }
            (
                u32::from_be_bytes([data[16], data[17], data[18], data[19]]),
                u32::from_be_bytes([data[20], data[21], data[22], data[23]]),
            )
        }
        "image/gif" => {
            if data.len() < 10 {
                return None;
            }
            (
                u32::from(u16::from_le_bytes([data[6], data[7]])),
                u32::from(u16::from_le_bytes([data[8], data[9]])),
            )
        }
        "image/jpeg" => {
            let mut pos = 2usize;
            loop {
                while pos < data.len() && data[pos] == 0xFF {
                    pos += 1;
                }
                if pos >= data.len() {
                    return None;
                }
                let marker = data[pos];
                pos += 1;
                if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                    continue;
                }
                if marker == 0xD9 || pos + 2 > data.len() {
                    return None;
                }
                let seg_len = usize::from(be_u16(&data[pos..pos + 2]));
                if seg_len < 2 || pos + seg_len > data.len() {
                    return None;
                }
                let is_sof = matches!(
                    marker,
                    0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
                );
                if is_sof {
                    if seg_len < 7 {
                        return None;
                    }
                    let h = u32::from(be_u16(&data[pos + 3..pos + 5]));
                    let w = u32::from(be_u16(&data[pos + 5..pos + 7]));
                    return (w > 0 && h > 0).then_some((w, h));
                }
                pos += seg_len;
            }
        }
        "image/webp" => {
            if data.len() < 16 || &data[12..16] != b"VP8X" {
                // Try VP8 (lossy) or VP8L (lossless) chunks below.
                return webp_simple_dimensions(data);
            }
            if data.len() < 30 {
                return None;
            }
            let w1 = u32::from(data[24]) | (u32::from(data[25]) << 8) | (u32::from(data[26]) << 16);
            let h1 = u32::from(data[27]) | (u32::from(data[28]) << 8) | (u32::from(data[29]) << 16);
            (w1.saturating_add(1), h1.saturating_add(1))
        }
        _ => return None,
    };
    (w > 0 && h > 0).then_some((w, h))
}

fn webp_simple_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 30 || &data[12..16] != b"VP8 " && &data[12..16] != b"VP8L" {
        return None;
    }
    if &data[12..16] == b"VP8 " {
        if data[23] != 0x9D || data[24] != 0x01 || data[25] != 0x2A {
            return None;
        }
        let w = u32::from(u16::from_le_bytes([data[26], data[27]]) & 0x3FFF);
        let h = u32::from(u16::from_le_bytes([data[28], data[29]]) & 0x3FFF);
        (w > 0 && h > 0).then_some((w, h))
    } else {
        if data[20] != 0x2F || data.len() < 25 {
            return None;
        }
        let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
        let w = (bits & 0x3FFF).saturating_add(1);
        let h = ((bits >> 14) & 0x3FFF).saturating_add(1);
        Some((w, h))
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i < input.len() {
        let b0 = input[i];
        let b1 = input.get(i + 1).copied();
        let b2 = input.get(i + 2).copied();
        let triple =
            (u32::from(b0) << 16) | (u32::from(b1.unwrap_or(0)) << 8) | u32::from(b2.unwrap_or(0));
        let i0 = usize::try_from((triple >> 18) & 0x3F).unwrap_or(0);
        let i1 = usize::try_from((triple >> 12) & 0x3F).unwrap_or(0);
        out.push(char::from(TABLE[i0]));
        out.push(char::from(TABLE[i1]));
        match (b1, b2) {
            (Some(_), Some(_)) => {
                let i2 = usize::try_from((triple >> 6) & 0x3F).unwrap_or(0);
                let i3 = usize::try_from(triple & 0x3F).unwrap_or(0);
                out.push(char::from(TABLE[i2]));
                out.push(char::from(TABLE[i3]));
            }
            (Some(_), None) => {
                let i2 = usize::try_from((triple >> 6) & 0x3F).unwrap_or(0);
                out.push(char::from(TABLE[i2]));
                out.push('=');
            }
            (None, _) => {
                out.push('=');
                out.push('=');
            }
        }
        i += 3;
    }
    out
}

static IMAGE_CACHE: OnceLock<Mutex<Vec<(String, String)>>> = OnceLock::new();

fn image_cache() -> &'static Mutex<Vec<(String, String)>> {
    IMAGE_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn store_image_data_url(envelope: &str, data_url: &str) {
    let mut cache = image_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|(k, _)| k != envelope);
    cache.push((envelope.to_string(), data_url.to_string()));
    while cache.len() > MAX_CACHED_IMAGES {
        cache.remove(0);
    }
}

pub fn lookup_image_data_url(envelope: &str) -> Option<String> {
    let cache = image_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .iter()
        .find(|(k, _)| k == envelope)
        .map(|(_, v)| v.clone())
}

pub fn execute_read_image_tool(
    args: &Value,
    roots: &[PathBuf],
    route: Option<&ImageRouteInfo>,
) -> Result<String, String> {
    let spec = read_image_tool_spec();
    let schema: Value = serde_json::from_str(&spec.parameters_json)
        .map_err(|e| format!("internal read_image schema error: {e}"))?;
    validate_tool_args(&schema, args, &["file_path"], None)?;

    let raw = args.get("file_path").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("file_path must be a non-empty string".to_string());
    }
    let extension = node_extname(raw);
    let declared = media_type_for_extension(&extension);
    if declared.is_none() && !extension.is_empty() {
        return Err(format!(
            "cannot read \"{raw}\": the {extension} extension does not declare a supported image format; read_image accepts PNG/JPEG/WebP/GIF files, including extension-less files in those formats"
        ));
    }

    let Some(route) = route else {
        return Err(format!(
            "cannot read \"{raw}\" as an image: the current model route could not be resolved"
        ));
    };
    if !route.supports_images {
        return Err(format!(
            "cannot read \"{raw}\" as an image: model \"{}\" does not declare image input; switch to an image-capable model to read images",
            route.model_label
        ));
    }

    let resolved = super::resolve_inside(roots, raw)?;
    let display = resolved.to_string_lossy().to_string();
    let meta = match std::fs::metadata(&resolved) {
        Ok(m) => m,
        Err(_) => return Err(format!("cannot read \"{display}\": not found")),
    };
    if !meta.is_file() {
        return Err(format!("cannot read \"{display}\": not a regular file"));
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "cannot read \"{display}\": {} bytes exceeds the {MAX_IMAGE_BYTES}-byte limit",
            meta.len()
        ));
    }

    let bytes = std::fs::read(&resolved).map_err(|e| format!("cannot read \"{display}\": {e}"))?;
    let sniffed = sniff_image_media_type(&bytes);
    let media_type = match (declared, sniffed) {
        (Some(d), Some(s)) => {
            if d != s {
                return Err(format!(
                    "cannot read \"{display}\": the {extension} extension declares {d}, but the bytes use a different image format; rename the file to match its actual format if it is PNG/JPEG/WebP/GIF, or convert it to one of those formats"
                ));
            }
            d
        }
        (Some(_), None) => {
            return Err(format!(
                "cannot read \"{display}\": the bytes do not decode as a supported PNG/JPEG/WebP/GIF image; the file may be truncated or corrupt"
            ));
        }
        (None, Some(s)) => s,
        (None, None) => {
            return Err(format!(
                "cannot read \"{display}\": the file content is not a supported image format; read_image accepts PNG/JPEG/WebP/GIF"
            ));
        }
    };

    let Some((w, h)) = image_dimensions(&bytes, media_type) else {
        return Err(format!(
            "cannot read \"{display}\": the bytes do not decode as a supported PNG/JPEG/WebP/GIF image; the file may be truncated or corrupt"
        ));
    };
    if w > MAX_IMAGE_DIMENSION || h > MAX_IMAGE_DIMENSION {
        return Err(format!(
            "cannot read \"{display}\": at least one image side exceeds the {MAX_IMAGE_DIMENSION}px limit; downscale the image and read the smaller copy"
        ));
    }
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    if pixels > MAX_IMAGE_PIXELS {
        return Err(format!(
            "cannot read \"{display}\": the image exceeds the {MAX_IMAGE_PIXELS}-pixel decoded-size limit; downscale the image and read the smaller copy"
        ));
    }

    let process_path = std::fs::canonicalize(&resolved)
        .unwrap_or_else(|_| PathBuf::from(&resolved))
        .to_string_lossy()
        .to_string();
    let envelope = format!(
        "<path>{process_path}</path>\n<type>image</type>\n<content>\n{media_type} image, {w}x{h} px, {} bytes\n</content>",
        bytes.len()
    );
    let data_url = format!("data:{media_type};base64,{}", base64_encode(&bytes));
    store_image_data_url(&envelope, &data_url);
    Ok(envelope)
}
