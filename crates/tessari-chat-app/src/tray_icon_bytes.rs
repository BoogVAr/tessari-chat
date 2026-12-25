//! Embedded monochrome brand tray icon (`logo-mark.svg` silhouette, 32x32 RGBA).
//! Pure black RGB on transparent alpha for macOS template tinting; zero new crate deps.

pub(crate) const TRAY_WIDTH: u32 = 32;
pub(crate) const TRAY_HEIGHT: u32 = 32;

const ALPHA_RLE: &[u16] = &[
    0xff00, 0x8c00, 0x01b0, 0x09ff, 0x0199, 0x1400, 0x0166, 0x0aff, 0x0113, 0x1200, 0x0199, 0x0151,
    0x0140, 0x0100, 0x08ff, 0x01bf, 0x0100, 0x0160, 0x1200, 0x0140, 0x0153, 0x0200, 0x0153, 0x0120,
    0x03ff, 0x0146, 0x012d, 0x0300, 0x0166, 0x1100, 0x0140, 0x0100, 0x01c2, 0x0166, 0x024d, 0x03ff,
    0x024d, 0x0171, 0x01b8, 0x014d, 0x01b1, 0x0199, 0x0f00, 0x010a, 0x0240, 0x0300, 0x0166, 0x03ff,
    0x0160, 0x0400, 0x0126, 0x1000, 0x018f, 0x016c, 0x010d, 0x0200, 0x0159, 0x0100, 0x03ff, 0x0100,
    0x0113, 0x0200, 0x0166, 0x1300, 0x014d, 0x014e, 0x0166, 0x0159, 0x0100, 0x03ff, 0x0100, 0x0166,
    0x0260, 0x1500, 0x0199, 0x0300, 0x03ff, 0x0300, 0x0160, 0x1900, 0x03ff, 0x1e00, 0x01ff, 0xff00,
    0x3000,
];

pub(crate) fn decode_tray_rgba() -> [u8; 4096] {
    let mut out = [0u8; 4096];
    let mut idx = 0usize;
    for &entry in ALPHA_RLE {
        let count = usize::from(entry >> 8);
        let val = u8::try_from(entry & 0xff).unwrap_or(0);
        for _ in 0..count {
            if let Some(slot) = out.get_mut(idx.saturating_mul(4).saturating_add(3)) {
                *slot = val;
            }
            idx = idx.saturating_add(1);
        }
    }
    out
}

pub(crate) fn tray_template_rgba() -> (Vec<u8>, u32, u32) {
    (decode_tray_rgba().to_vec(), TRAY_WIDTH, TRAY_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::{tray_template_rgba, TRAY_HEIGHT, TRAY_WIDTH};

    fn pixel(data: &[u8], x: usize, y: usize) -> (u8, u8, u8, u8) {
        let o = (y * usize::try_from(TRAY_WIDTH).unwrap_or(32) + x) * 4;
        (data[o], data[o + 1], data[o + 2], data[o + 3])
    }

    #[test]
    fn tray_template_dimensions_and_pure_black_transparent_pixels() {
        assert_eq!((TRAY_WIDTH, TRAY_HEIGHT), (32, 32));
        let (rgba, w, h) = tray_template_rgba();
        assert_eq!((w, h), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
            assert_eq!(
                pixel(&rgba, x, y).3,
                0,
                "corner ({x},{y}) must be transparent"
            );
        }
        for y in 0..32_usize {
            for x in 0..32_usize {
                let (r, g, b, a) = pixel(&rgba, x, y);
                if a > 0 {
                    assert_eq!((r, g, b), (0, 0, 0), "pixel ({x},{y}) not pure black RGB");
                }
            }
        }
        let png = include_bytes!("../assets/tray-template.png");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "asset is PNG signature");
        assert_eq!(&png[16..20], &32u32.to_be_bytes(), "PNG width 32");
        assert_eq!(&png[20..24], &32u32.to_be_bytes(), "PNG height 32");
        assert_eq!((png[24], png[25]), (8, 6), "PNG 8-bit RGBA color type");
    }

    #[test]
    fn tray_template_is_brand_t_with_mesh_not_badge_or_bubble() {
        let (rgba, _, _) = tray_template_rgba();
        let nonzero = (0..32)
            .flat_map(|y| (0..32).map(move |x| (x, y)))
            .filter(|&(x, y)| pixel(&rgba, x, y).3 > 0)
            .count();
        let ratio = nonzero as f64 / 1024.0;
        assert!(
            (0.03..=0.60).contains(&ratio),
            "silhouette alpha ratio out of band: {ratio:.3}"
        );

        // Outer clear-space columns fully transparent -> not full-bleed rounded square badge or bubble.
        for x in 0..=6_usize {
            for y in 0..32_usize {
                assert_eq!(
                    pixel(&rgba, x, y).3,
                    0,
                    "left clear column {x} must be empty"
                );
            }
        }
        for x in 26..32_usize {
            for y in 0..32_usize {
                assert_eq!(
                    pixel(&rgba, x, y).3,
                    0,
                    "right clear column {x} must be empty"
                );
            }
        }

        // Bold T top bar: some row has a horizontal run >= 5 opaque pixels.
        let opaque = |x: usize, y: usize| pixel(&rgba, x, y).3 >= 128;
        let max_h_run = (0..32)
            .map(|y| {
                let mut best = 0;
                let mut cur = 0;
                for x in 0..32 {
                    if opaque(x, y) {
                        cur += 1;
                        best = best.max(cur);
                    } else {
                        cur = 0;
                    }
                }
                best
            })
            .max()
            .unwrap_or(0);
        assert!(
            max_h_run >= 5,
            "expected solid T horizontal bar run >=5 px, got {max_h_run}"
        );

        // Vertical T stem: some column has vertical run >= 5 opaque pixels below top bar.
        let max_v_run = (0..32)
            .map(|x| {
                let mut best = 0;
                let mut cur = 0;
                for y in 10..24 {
                    if opaque(x, y) {
                        cur += 1;
                        best = best.max(cur);
                    } else {
                        cur = 0;
                    }
                }
                best
            })
            .max()
            .unwrap_or(0);
        assert!(
            max_v_run >= 5,
            "expected solid T vertical stem run >=5 px, got {max_v_run}"
        );

        // Mesh / nodes beyond solid T core: semi-transparent or outer-mesh pixels present on both sides.
        let side_alpha = |x0: usize, x1: usize| {
            (x0..x1)
                .any(|x| (0..32).any(|y| pixel(&rgba, x, y).3 > 0 && pixel(&rgba, x, y).3 < 128))
        };
        assert!(
            side_alpha(7, 12) && side_alpha(20, 26),
            "network mesh flanks must be present beside T stem"
        );
    }
}
