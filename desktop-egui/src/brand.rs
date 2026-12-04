//! The ripbi mark: a dependency tree on a green tile. The root reaches one
//! live node; its other branch is ripped and that node hollow, the unused
//! object ripbi finds. Defined once on a 64-unit grid and drawn two ways:
//! painted in the header and rasterized for the window icon.
//! `docs/media/ripbi-mark.svg` is the same geometry.

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, Vec2, pos2};

const TILE: Color32 = Color32::from_rgb(0x2e, 0xa0, 0x43);
const GRID: f32 = 64.0;
const CORNER: f32 = 14.0;
const NODE: f32 = 6.0;
const EDGE: f32 = 4.0;
const RING: f32 = 3.0;
/// Opacity of the ripped branch.
const FADED: f32 = 0.45;

const ROOT: Pos2 = pos2(32.0, 17.0);
const LIVE: Pos2 = pos2(19.0, 46.0);
const DEAD: Pos2 = pos2(45.0, 46.0);
/// The ripped edge's two pieces, as fractions of root → dead node.
const PIECES: [(f32, f32); 2] = [(0.0, 0.34), (0.56, 0.68)];

enum Mark {
    Disc(Pos2, f32),
    Ring(Pos2, f32, f32),
    Bar(Pos2, Pos2, f32),
}

/// White shapes over the tile, back to front, with their opacity. None
/// overlap at partial opacity, so drawing order only matters at the root.
fn marks() -> [(Mark, f32); 6] {
    let along = |t: f32| ROOT + (DEAD - ROOT) * t;
    [
        (Mark::Bar(ROOT, LIVE, EDGE), 1.0),
        (
            Mark::Bar(along(PIECES[0].0), along(PIECES[0].1), EDGE),
            FADED,
        ),
        (
            Mark::Bar(along(PIECES[1].0), along(PIECES[1].1), EDGE),
            FADED,
        ),
        (Mark::Ring(DEAD, NODE, RING), FADED),
        (Mark::Disc(ROOT, NODE), 1.0),
        (Mark::Disc(LIVE, NODE), 1.0),
    ]
}

/// Paints the mark filling `rect` (keep it square).
pub fn paint(painter: &egui::Painter, rect: Rect) {
    let scale = rect.width() / GRID;
    let at = |p: Pos2| rect.min + p.to_vec2() * scale;
    painter.rect_filled(rect, CORNER * scale, TILE);
    for (mark, opacity) in marks() {
        let white = Color32::WHITE.gamma_multiply(opacity);
        match mark {
            Mark::Disc(c, r) => {
                painter.circle_filled(at(c), r * scale, white);
            }
            Mark::Ring(c, r, w) => {
                painter.circle_stroke(at(c), r * scale, Stroke::new(w * scale, white));
            }
            Mark::Bar(a, b, w) => {
                painter.line_segment([at(a), at(b)], Stroke::new(w * scale, white));
            }
        }
    }
}

pub fn window_icon() -> egui::IconData {
    if cfg!(target_os = "macos") {
        // eframe sends these pixels directly to the Dock. Finder applies this
        // 25-pixel inset itself when rendering the bundle icon at 256 pixels.
        icon(256, 25)
    } else {
        icon(64, 0)
    }
}

fn icon(size: u32, inset: u32) -> egui::IconData {
    let pixel = GRID / (size - 2 * inset) as f32;
    let inset = inset as f32;
    let cover = |distance: f32| (0.5 - distance / pixel).clamp(0.0, 1.0);
    let marks = marks();
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let p = pos2(
                (x as f32 + 0.5 - inset) * pixel,
                (y as f32 + 0.5 - inset) * pixel,
            );
            let alpha = cover(rounded_square(p));
            let mut rgb = [TILE.r(), TILE.g(), TILE.b()].map(f32::from);
            for (mark, opacity) in &marks {
                let a = cover(distance(mark, p)) * opacity;
                rgb = rgb.map(|c| c + (255.0 - c) * a);
            }
            rgba.extend(rgb.map(|c| c.round() as u8));
            rgba.push((alpha * 255.0).round() as u8);
        }
    }
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn rounded_square(p: Pos2) -> f32 {
    let half = GRID / 2.0;
    let q = (p - pos2(half, half)).abs() - Vec2::splat(half - CORNER);
    q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - CORNER
}

fn distance(mark: &Mark, p: Pos2) -> f32 {
    match *mark {
        Mark::Disc(c, r) => p.distance(c) - r,
        Mark::Ring(c, r, w) => (p.distance(c) - r).abs() - w / 2.0,
        Mark::Bar(a, b, w) => {
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0);
            p.distance(a + ab * t) - w / 2.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn icon_files_match_the_mark() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let files = [
            ("ripbi.ico", ico(&[16, 24, 32, 48, 64, 256])),
            ("ripbi.png", png(icon(256, 0))),
        ];
        let write = std::env::var_os("RIPBI_WRITE_ICONS").is_some();
        for (name, bytes) in files {
            let path = dir.join(name);
            if write {
                std::fs::write(&path, &bytes).unwrap();
            } else {
                assert!(
                    std::fs::read(&path).ok() == Some(bytes),
                    "assets/{name} is stale: run `RIPBI_WRITE_ICONS=1 cargo test`"
                );
            }
        }
    }

    fn png(icon: egui::IconData) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, icon.width, icon.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&icon.rgba).unwrap();
        writer.finish().unwrap();
        out
    }

    /// An ICO of PNG images, which Windows reads since Vista.
    fn ico(sizes: &[u32]) -> Vec<u8> {
        let images: Vec<_> = sizes.iter().map(|&size| png(icon(size, 0))).collect();
        let mut out = Vec::new();
        out.extend(0u16.to_le_bytes());
        out.extend(1u16.to_le_bytes()); // icon
        out.extend((sizes.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * sizes.len() as u32;
        for (&size, image) in sizes.iter().zip(&images) {
            let side = if size >= 256 { 0 } else { size as u8 }; // 0 means 256
            out.extend([side, side, 0, 0]);
            out.extend(1u16.to_le_bytes()); // planes
            out.extend(32u16.to_le_bytes()); // bits per pixel
            out.extend((image.len() as u32).to_le_bytes());
            out.extend(offset.to_le_bytes());
            offset += image.len() as u32;
        }
        images.iter().for_each(|image| out.extend(image));
        out
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_icons_match_the_mark() {
        let temp = tempfile::tempdir().unwrap();
        let asset = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/ripbi.icns");
        let iconset = temp.path().join("ripbi.iconset");
        let slots = [16, 32, 128, 256, 512].into_iter().flat_map(|points| {
            [("", 1), ("@2x", 2)].map(move |(suffix, scale)| {
                (
                    format!("icon_{points}x{points}{suffix}.png"),
                    points * scale,
                )
            })
        });

        let run_iconutil = |format: &str, input: &Path, output: &Path| {
            let result = std::process::Command::new("iconutil")
                .args(["-c", format, "-o"])
                .arg(output)
                .arg(input)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "iconutil: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        };

        let generated = temp.path().join("ripbi.icns");
        let write = std::env::var_os("RIPBI_WRITE_ICONS").is_some();
        let bundle_icon = if write {
            std::fs::create_dir(&iconset).unwrap();
            for (name, size) in slots.clone() {
                std::fs::write(iconset.join(name), png(icon(size, 0))).unwrap();
            }
            run_iconutil("icns", &iconset, &generated);
            &generated
        } else {
            &asset
        };

        // Decode the committed asset the way macOS does. Comparing container
        // bytes alone missed corrupt Finder thumbnails in the small slots.
        let decoded = temp.path().join("decoded.iconset");
        run_iconutil("iconset", bundle_icon, &decoded);
        for (name, size) in slots {
            let actual = image::open(decoded.join(&name)).unwrap().to_rgba8();
            assert_eq!(actual.dimensions(), (size, size), "{name}");
            let expected = icon(size, 0);
            for (i, (pixel, reference)) in actual
                .pixels()
                .zip(expected.rgba.as_chunks::<4>().0)
                .enumerate()
            {
                assert_eq!(pixel[3], reference[3], "{name} alpha at pixel {i}");
                // The legacy 16- and 32-pixel slots round-trip their mask
                // separately, which can change RGB along translucent edges.
                if pixel[3] == 255 {
                    assert_eq!(&pixel.0[..3], &reference[..3], "{name} color at pixel {i}");
                }
            }
        }
        if write {
            std::fs::copy(generated, asset).unwrap();
        }
    }

    fn pixel(icon: &egui::IconData, at: Pos2) -> [u8; 4] {
        let scale = icon.width as f32 / GRID;
        let (x, y) = ((at.x * scale) as usize, (at.y * scale) as usize);
        let i = (y * icon.width as usize + x) * 4;
        icon.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn icon_is_a_green_tile_with_a_white_live_node() {
        let icon = icon(64, 0);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert_eq!(
            pixel(&icon, pos2(0.5, 0.5))[3],
            0,
            "corners are transparent"
        );
        assert_eq!(pixel(&icon, pos2(32.0, 60.0)), [0x2e, 0xa0, 0x43, 255]);
        assert_eq!(pixel(&icon, LIVE), [255, 255, 255, 255]);
        let hollow = pixel(&icon, DEAD);
        assert_eq!(hollow, [0x2e, 0xa0, 0x43, 255], "the dead node is hollow");
    }

    #[test]
    fn finder_tile_reaches_all_four_edges() {
        let icon = icon(16, 0);
        for point in [
            pos2(0.0, 32.0),
            pos2(63.0, 32.0),
            pos2(32.0, 0.0),
            pos2(32.0, 63.0),
        ] {
            assert_eq!(pixel(&icon, point), [0x2e, 0xa0, 0x43, 255]);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dock_tile_matches_finders_visible_size() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        let alpha = |x: usize, y: usize| icon.rgba[(y * 256 + x) * 4 + 3];
        for i in 0..256 {
            let expected = if (25..231).contains(&i) { 255 } else { 0 };
            assert_eq!(alpha(i, 128), expected, "horizontal center at {i}");
            assert_eq!(alpha(128, i), expected, "vertical center at {i}");
        }
    }
}
