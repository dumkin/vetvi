//! Decode the two sides of the exact Git comparison on the patch worker.
//! Nothing in a frame is a URL. A missing side and a failed read differ.
use crate::read::{Change, FileVersion};
use anyhow::{Context, Result, ensure};
use gpui::RenderImage;
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use std::{io::Cursor, path::Path, sync::Arc};

// A 4K screenshot fits, but a tiny compressed file cannot turn into an
// unbounded texture. Bound the enclosing rectangle as well as both inputs.
const MAX_EDGE: u32 = 8192;
const MAX_PIXELS: u64 = 12_000_000;
const MAX_DECODE: u64 = 64 * 1024 * 1024;

pub struct Still {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub format: &'static str,
}

pub struct Preview {
    pub before: Option<Still>,
    pub after: Option<Still>,
    /// A failed side must never be mistaken for an addition or deletion.
    pub warning: Option<String>,
    pub difference: Option<Arc<RenderImage>>,
    pub width: u32,
    pub height: u32,
    pub changed: u64,
    pub total: u64,
    pub region: Option<Region>,
}

/// Pixel coordinates, with the right and bottom edges exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

fn format_name(format: ImageFormat) -> Option<&'static str> {
    Some(match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Ico => "ICO",
        _ => return None,
    })
}

pub fn candidate(file: &Change) -> bool {
    std::iter::once(&file.path)
        .chain(file.original_path.as_ref())
        .any(|path| {
            ImageFormat::from_path(path)
                .ok()
                .and_then(format_name)
                .is_some()
                || path
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("apng"))
        })
}

struct Decoded {
    pixels: RgbaImage,
    bytes: usize,
    format: &'static str,
}

fn check_dimensions(width: u32, height: u32) -> Result<()> {
    ensure!(width > 0 && height > 0, "Empty image");
    ensure!(
        width.max(height) <= MAX_EDGE && u64::from(width) * u64::from(height) <= MAX_PIXELS,
        "Image exceeds the 12 MP or 8192 px preview limit"
    );
    Ok(())
}

fn decode(bytes: &[u8]) -> Result<Decoded> {
    let format = image::guess_format(bytes).context("Unrecognized image data")?;
    let name = format_name(format).context("Unsupported image format")?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_DECODE);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let unavailable = |e: image::ImageError| match e {
        image::ImageError::Limits(_) => anyhow::anyhow!("{name} exceeds the image preview limits"),
        image::ImageError::Unsupported(_) => anyhow::anyhow!("Unsupported {name} encoding"),
        _ => anyhow::anyhow!("Cannot decode {name} data"),
    };
    let mut decoder = reader.into_decoder().map_err(unavailable)?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height)?;
    ensure!(
        decoder.total_bytes() <= MAX_DECODE,
        "Image exceeds the decode limit"
    );
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(unavailable)?;
    image.apply_orientation(orientation);
    Ok(Decoded {
        pixels: image.into_rgba8(),
        bytes: bytes.len(),
        format: name,
    })
}

fn texture(pixels: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

impl Decoded {
    fn render(self) -> Still {
        let mut pixels = self.pixels;
        let (width, height) = pixels.dimensions();
        // Flatten each side onto the same transparency grid *after* comparison.
        // Opacity now crossfades two opaque surfaces without the old version
        // bleeding through transparent parts of the new one at 100 percent.
        for (x, y, p) in pixels.enumerate_pixels_mut() {
            let a = u32::from(p[3]);
            if a != 255 {
                let bg = if ((x / 10) ^ (y / 10)) & 1 == 0 {
                    192
                } else {
                    228
                };
                for channel in &mut p.0[..3] {
                    *channel = ((u32::from(*channel) * a + bg * (255 - a) + 127) / 255) as u8;
                }
                p[3] = 255;
            }
            p.0.swap(0, 2); // GPUI texture bytes are BGRA.
        }
        Still {
            image: texture(pixels),
            width,
            height,
            bytes: self.bytes,
            format: self.format,
        }
    }
}

impl Preview {
    pub fn read(root: &Path, file: &Change) -> Result<Self> {
        ensure!(
            !file.gitlink() && !file.symlink() && file.status != 'U',
            "Not a regular file"
        );
        let side = |old| -> Result<Option<Decoded>> {
            let mode = if old { &file.old_mode } else { &file.new_mode };
            if mode == "000000" {
                return Ok(None);
            }
            let bytes = FileVersion::side(file, old)?.read(root)?;
            decode(&bytes).map(Some)
        };
        if file.old_oid == file.new_oid && file.old_oid.bytes().any(|v| v != b'0') {
            // A pure rename has no second set of pixels to decode or upload.
            return Self::compare(None, side(false)?);
        }
        let (before, after, warning) = match (side(true), side(false)) {
            (Ok(a), Ok(b)) => (a, b, None),
            (Err(err), Ok(Some(b))) => (None, Some(b), Some(format!("Before unavailable · {err}"))),
            (Ok(Some(a)), Err(err)) => (Some(a), None, Some(format!("After unavailable · {err}"))),
            (Err(err), _) | (_, Err(err)) => return Err(err),
        };
        let mut preview = Self::compare(before, after)?;
        preview.warning = warning;
        Ok(preview)
    }

    fn compare(before: Option<Decoded>, after: Option<Decoded>) -> Result<Self> {
        let size = |d: &Option<Decoded>| d.as_ref().map_or((0, 0), |d| d.pixels.dimensions());
        let (aw, ah) = size(&before);
        let (bw, bh) = size(&after);
        let (width, height) = (aw.max(bw), ah.max(bh));
        check_dimensions(width, height)?;
        let area = |x, y| u64::from(x) * u64::from(y);
        let total = area(aw, ah) + area(bw, bh) - area(aw.min(bw), ah.min(bh));
        let mut changed = 0;
        let mut region = Region {
            left: width,
            top: height,
            right: 0,
            bottom: 0,
        };
        // Align at the top left and compare unscaled RGBA, including alpha.
        // The empty corner of a landscape vs portrait pair belongs to neither.
        let difference = before.as_ref().zip(after.as_ref()).map(|(a, b)| {
            let map = RgbaImage::from_fn(width, height, |x, y| {
                let a = a.pixels.get_pixel_checked(x, y);
                let b = b.pixels.get_pixel_checked(x, y);
                if a != b {
                    changed += 1;
                    region.left = region.left.min(x);
                    region.right = region.right.max(x + 1);
                    region.top = region.top.min(y);
                    region.bottom = region.bottom.max(y + 1);
                    // Hot pink in BGRA. This includes pixels unique to one side.
                    Rgba([124, 64, 255, 255])
                } else if let Some(p) = b {
                    let luma =
                        (54 * u32::from(p[0]) + 183 * u32::from(p[1]) + 19 * u32::from(p[2])) >> 8;
                    let gray = 27 + ((luma * u32::from(p[3])) >> 10) as u8;
                    Rgba([gray + 9, gray + 4, gray, 255])
                } else {
                    Rgba([0; 4])
                }
            });
            texture(map)
        });
        Ok(Self {
            before: before.map(Decoded::render),
            after: after.map(Decoded::render),
            warning: None,
            width,
            height,
            difference,
            changed,
            total,
            region: (changed > 0).then_some(region),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32) -> Decoded {
        Decoded {
            pixels: RgbaImage::from_pixel(width, height, Rgba([12, 34, 56, 255])),
            bytes: 0,
            format: "PNG",
        }
    }

    fn encoded(format: ImageFormat) -> Vec<u8> {
        let mut buffer = Cursor::new(Vec::new());
        let img = DynamicImage::ImageRgba8(solid(5, 7).pixels);
        if format == ImageFormat::Jpeg {
            img.into_rgb8().write_to(&mut buffer, format).unwrap();
        } else {
            img.write_to(&mut buffer, format).unwrap();
        }
        buffer.into_inner()
    }

    #[test]
    fn supported_formats_are_identified_from_the_bytes() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::WebP,
            ImageFormat::Gif,
            ImageFormat::Bmp,
            ImageFormat::Ico,
        ] {
            let bytes = encoded(format);
            let frame = decode(&bytes).unwrap();
            assert_eq!(frame.format, format_name(format).unwrap());
            assert_eq!(frame.pixels.dimensions(), (5, 7));
            assert!(decode(&bytes[..10]).is_err());
        }
        assert!(decode(b"<svg onload='external'></svg>").is_err());
        assert!(check_dimensions(MAX_EDGE + 1, 1).is_err());
        assert!(check_dimensions(8000, 8000).is_err());
        assert!(check_dimensions(3840, 2160).is_ok());
    }

    #[test]
    fn transparent_pixels_and_channel_order_are_exact() {
        let old = solid(2, 2);
        let mut new = solid(2, 2);
        new.pixels.get_pixel_mut(1, 0)[3] -= 1;
        let p = Preview::compare(Some(old), Some(new)).unwrap();
        assert_eq!((p.changed, p.total), (1, 4));
        assert_eq!(
            p.region,
            Some(Region {
                left: 1,
                top: 0,
                right: 2,
                bottom: 1
            })
        );
        let mask = p.difference.unwrap();
        let mask = mask.as_bytes(0).unwrap();
        assert_eq!(mask[4..8], [124, 64, 255, 255]);
        assert_ne!(mask[..4], mask[4..8]);
        let old = p.before.unwrap();
        assert_eq!(old.image.as_bytes(0).unwrap()[..4], [56, 34, 12, 255]);
    }

    #[test]
    fn differently_sized_images_use_the_union_of_covered_pixels() {
        let p = Preview::compare(Some(solid(3, 1)), Some(solid(1, 2))).unwrap();
        assert_eq!((p.width, p.height, p.changed, p.total), (3, 2, 3, 4));
        assert_eq!(p.difference.unwrap().as_bytes(0).unwrap()[16..20], [0; 4]);
        let same = Preview::compare(Some(solid(2, 1)), Some(solid(2, 1))).unwrap();
        assert_eq!((same.changed, same.total), (0, 2));
        assert_eq!(same.region, None);
        let single = Preview::compare(None, Some(solid(1, 1))).unwrap();
        assert!(single.before.is_none() && single.difference.is_none());
        assert!(Preview::compare(Some(solid(8192, 1)), Some(solid(1, 8192))).is_err());
        assert!(Preview::compare(None, None).is_err());
    }

    #[test]
    fn reviews_use_frozen_blobs_and_keep_index_and_disk_separate() -> Result<()> {
        use crate::{Mode, Review, inspector::RenderedPatch, read};
        use std::fs;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let git = |args: &[&str]| -> Result<()> {
            let mut cmd = std::process::Command::new(vetvi_git::git_path());
            for (k, _) in std::env::vars_os() {
                if k.to_string_lossy().starts_with("GIT_") {
                    cmd.env_remove(k);
                }
            }
            let out = cmd
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", root.join("missing.gitconfig"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_ALLOW_PROTOCOL", "file")
                .env("GIT_TERMINAL_PROMPT", "0")
                .args([
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=test@example.org",
                    "-c",
                    "commit.gpgSign=false",
                ])
                .args(args)
                .output()?;
            ensure!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(())
        };
        git(&["init", "--initial-branch=main"])?;
        let name = "screenshot [1].png";
        let path = root.join(name);
        let mut first = solid(40, 30).pixels;
        first.save(&path)?;
        git(&["add", "--", name])?;
        git(&["commit", "-m", "Initial image"])?;
        first.get_pixel_mut(10, 11)[1] += 1;
        first.save(&path)?;
        git(&["add", "--", name])?;
        first.get_pixel_mut(25, 28)[2] -= 1;
        first.save(&path)?;
        let mut status = read::status(root)?;
        let file = status.files.pop().unwrap();
        let work = |mode| -> Result<Arc<Preview>> {
            let (patch, change) = read::working_patch(root, mode, &file, false, 3)?;
            let view = RenderedPatch::prepare(root, change, patch);
            assert!(view.patch.binary && view.diff.lines.is_empty());
            view.summary.image.context("Missing image")
        };
        for (mode, x, y) in [(Mode::Staged, 10, 11), (Mode::Unstaged, 25, 28)] {
            let p = work(mode)?;
            assert_eq!(p.changed, 1);
            let r = p.region.unwrap();
            assert_eq!((r.left, r.top), (x, y));
        }
        git(&["commit", "-m", "Change one pixel"])?;
        let request = Review::Commit {
            oid: "HEAD".into(),
            parent: 0,
        };
        let frozen = read::review(root, &request)?;
        git(&["mv", name, "relocated.png"])?;
        git(&["commit", "-m", "Move without edits"])?;
        fs::write(root.join("relocated.png"), b"\x89PNG\r\n\x1a\n\0bad")?;
        let moved = read::review(root, &request)?;
        let change = &moved.files[0];
        assert_eq!(change.original_path.as_deref(), Some(name));
        let patch = read::patch(root, &moved, change, false)?;
        let view = RenderedPatch::prepare(root, change.clone(), patch);
        let one = view.summary.image.context("Missing image on a rename")?;
        assert!(view.patch.binary && one.after.is_some() && one.before.is_none());
        let pair = Preview::read(root, &frozen.files[0])?;
        assert_eq!(pair.region.unwrap().left, 10);
        let broken = read::status(root)?.files.pop().unwrap();
        let (patch, change) = read::working_patch(root, Mode::Unstaged, &broken, false, 3)?;
        let fallback = RenderedPatch::prepare(root, change, patch);
        let image = fallback
            .summary
            .image
            .context("Original image should still be visible")?;
        assert!(image.before.is_some() && image.after.is_none());
        assert!(image.difference.is_none() && image.region.is_none());
        assert_eq!(
            image.warning.as_deref(),
            Some("After unavailable · Cannot decode PNG data")
        );
        git(&["add", "--", "relocated.png"])?;
        git(&["commit", "-m", "Broken image"])?;
        first.save(root.join("relocated.png"))?;
        let fixed = read::status(root)?.files.pop().unwrap();
        let (_, change) = read::working_patch(root, Mode::Unstaged, &fixed, false, 3)?;
        let image = Preview::read(root, &change)?;
        assert!(image.before.is_none() && image.after.is_some());
        assert_eq!(
            image.warning.as_deref(),
            Some("Before unavailable · Cannot decode PNG data")
        );
        fs::write(root.join("unreadable.png"), b"\x89PNG\r\n\x1a\n\0bad")?;
        let invalid = read::status(root)?
            .files
            .into_iter()
            .find(|f| f.untracked())
            .unwrap();
        let (patch, change) = read::working_patch(root, Mode::Untracked, &invalid, false, 3)?;
        let fallback = RenderedPatch::prepare(root, change, patch);
        assert!(
            fallback.summary.image.is_none()
                && fallback.summary.label.contains("Image preview unavailable")
        );
        Ok(())
    }
}
