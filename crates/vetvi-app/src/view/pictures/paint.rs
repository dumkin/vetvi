//! Paint the image, pixel marker and wipe handle in a shared coordinate system.
use super::*;
use std::ops::Range;

const MAX_QUADS: usize = 24_576;

/// Large screenshots and difference masks often need only a few quads per
/// scanline. Charge one per run of equal pixels, with an early exit for
/// photographic content. Never scan the off-screen part of the texture.
fn fits_draw_budget(data: &[u8], width: usize, xs: Range<usize>, ys: Range<usize>) -> bool {
    let area = xs.len() * ys.len();
    if area <= MAX_QUADS {
        return true;
    }
    if area > 524_288 {
        return false;
    }
    let mut left = MAX_QUADS.saturating_sub(ys.len());
    for y in ys {
        let row = &data[(y * width + xs.start) * 4..(y * width + xs.end) * 4];
        for pair in row.windows(8).step_by(4) {
            if pair[..4] != pair[4..] {
                if left == 0 {
                    return false;
                }
                left -= 1;
            }
        }
    }
    true
}

// The default GPU sampler blends neighbors. Under a loupe a single changed
// pixel should have hard edges. Limit work to a small visible crop, merging
// equal pixels in a row without allocating another magnified bitmap.
fn magnify(w: &mut Window, l: Layout, clip: Bounds<Pixels>, image: &RenderImage) -> bool {
    if l.scale * l.density < GRID_ZOOM {
        return false;
    }
    let Some(data) = image.as_bytes(0) else {
        return false;
    };
    let dims = image.size(0);
    let width = dims.width.0 as usize;
    let range = |start: Pixels, end: Pixels, origin: Pixels, max: usize| {
        let at = |p: Pixels| f32::from(p - origin) / l.scale;
        (at(start).floor() as usize).min(max)..(at(end).ceil() as usize).min(max)
    };
    let xs = range(clip.left(), clip.right(), l.image.left(), width);
    let ys = range(
        clip.top(),
        clip.bottom(),
        l.image.top(),
        dims.height.0 as usize,
    );
    if !fits_draw_budget(data, width, xs.clone(), ys.clone()) {
        return false;
    }
    let at =
        |x: usize, y: usize| l.image.origin + point(px(x as f32 * l.scale), px(y as f32 * l.scale));
    for y in ys {
        let pixel = |x| &data[(y * width + x) * 4..][..4];
        let mut x = xs.start;
        while x < xs.end {
            let p = pixel(x);
            let mut next = x + 1;
            while next < xs.end && pixel(next) == p {
                next += 1;
            }
            if p[3] != 0 {
                let color = u32::from_le_bytes([p[0], p[1], p[2], 0]);
                w.paint_quad(gpui::fill(
                    Bounds::from_corners(at(x, y), at(next, y + 1)),
                    rgb(color),
                ));
            }
            x = next;
        }
    }
    true
}

// Pass the full image to the GPU even while panning. Clipping via a content
// mask avoids rounding the source rectangle and making the two sides jitter.
pub(super) fn draw(w: &mut Window, layout: Layout, clip: Bounds<Pixels>, image: &Arc<RenderImage>) {
    let dim = image.size(0);
    let bounds = Bounds::new(
        layout.image.origin,
        size(
            px(dim.width.0 as f32 * layout.scale),
            px(dim.height.0 as f32 * layout.scale),
        ),
    );
    if clip.size.width <= px(0.) || clip.size.height <= px(0.) {
        return;
    }
    w.with_content_mask(Some(ContentMask { bounds: clip }), |w| {
        if !magnify(w, layout, clip, image) {
            let _ = w.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false);
        }
    });
}

pub(super) const MARKER: u32 = 0xff407c;

/// Draw only visible boundaries. Cost scales with the number of visible
/// rows and columns, even when the source is a very large bitmap.
pub(super) fn pixel_grid(w: &mut Window, l: Layout) {
    let visible = l.image.intersect(&l.viewport);
    let step = px(l.scale);
    let stroke = px(1. / l.density);
    let lines = |origin: Pixels, start: Pixels, end: Pixels| {
        let first = (f32::from(start - origin) / l.scale).ceil().max(1.) as u32;
        let last = (f32::from(end - origin) / l.scale).ceil() as u32;
        (first..last).map(move |n| origin + step * n as f32)
    };
    let shade = rgba(0x12182464);
    for x in lines(l.image.left(), visible.left(), visible.right()) {
        w.paint_quad(gpui::fill(
            Bounds::new(point(x, visible.top()), size(stroke, visible.size.height)),
            shade,
        ));
    }
    for y in lines(l.image.top(), visible.top(), visible.bottom()) {
        w.paint_quad(gpui::fill(
            Bounds::new(point(visible.left(), y), size(visible.size.width, stroke)),
            shade,
        ));
    }
}

/// A very small difference can disappear completely during minification.
/// Mark the outside of the affected area, keeping its pixels unobstructed.
pub(super) fn locate_change(w: &mut Window, l: Layout, r: Region) {
    let span = (r.right - r.left).max(r.bottom - r.top) as f32 * l.scale;
    if span > 18. {
        return;
    }
    let center = l.image.origin
        + point(
            px((r.left + r.right) as f32 * 0.5 * l.scale),
            px((r.top + r.bottom) as f32 * 0.5 * l.scale),
        );
    let d = span * 0.5 + 6.;
    let mut path = PathBuilder::stroke(px(1.5));
    for (x, y) in [(1., 1.), (-1., 1.), (1., -1.), (-1., -1.)] {
        let p = center + point(px(x * d), px(y * d));
        path.move_to(p - point(px(x * 5.), px(0.)));
        path.line_to(p);
        path.line_to(p - point(px(0.), px(y * 5.)));
    }
    if let Ok(path) = path.build() {
        w.paint_path(path, rgb(MARKER));
    }
}

pub(super) fn divider(w: &mut Window, b: Bounds<Pixels>, edge: Pixels, c: Paint) {
    let center = point(edge, b.center().y);
    let at = |x, y| center + point(px(x), px(y));
    let stripe = Bounds::new(point(edge - px(1.), b.top()), size(px(2.), b.size.height));
    w.paint_quad(gpui::fill(stripe, rgb(c.accent)));
    w.paint_quad(
        gpui::fill(
            Bounds::new(at(-12., -12.), size(px(24.), px(24.))),
            rgb(c.accent),
        )
        .corner_radii(px(12.)),
    );
    let mut glyph = PathBuilder::stroke(px(1.5));
    for d in [-1., 1.] {
        glyph.move_to(at(d * 3., -4.));
        glyph.line_to(at(d * 7., 0.));
        glyph.line_to(at(d * 3., 4.));
    }
    if let Ok(path) = glyph.build() {
        w.paint_path(path, rgb(c.bg));
    }
}

#[cfg(test)]
mod tests {
    use super::fits_draw_budget;

    #[test]
    fn large_masks_are_crisp_and_noisy_images_stay_bounded() {
        let mut frame = vec![0u8; 480 * 270 * 4];
        for row in frame.as_chunks_mut::<{ 480 * 4 }>().0 {
            row[34 * 4..40 * 4].fill(255);
        }
        assert!(fits_draw_budget(&frame, 480, 0..480, 0..270));
        for (i, p) in frame.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if i % 480 >= 240 {
                p[0] = i as u8;
            }
        }
        assert!(fits_draw_budget(&frame, 480, 0..240, 14..240));
        assert!(!fits_draw_budget(&frame, 480, 0..480, 0..270));
        assert!(fits_draw_budget(&frame, 480, 256..352, 0..256));
        assert!(!fits_draw_budget(&frame, 480, 256..352, 0..257));
    }
}
