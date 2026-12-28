//! The tab bar uses the transparent mark. Desktop shells use the tile.
use gpui::{IntoElement, RenderImage, Styled, img, px};
use std::sync::{Arc, LazyLock};

const MARK: &[u8] = include_bytes!("../../../assets/brand/vetvi-64.png");
#[cfg(any(target_os = "linux", test))]
const ICON: &[u8] = include_bytes!("../../../packaging/vetvi-128.png");

fn decode(bytes: &[u8]) -> image::RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("valid embedded Vetvi artwork")
        .into_rgba8()
}

pub fn mark(size: f32) -> impl IntoElement {
    // GPUI caches sprites by image ID and expects the color channels in BGRA order.
    static OWL: LazyLock<Arc<RenderImage>> = LazyLock::new(|| {
        let mut pixels = decode(MARK);
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Arc::new(RenderImage::new([image::Frame::new(pixels)]))
    });
    img(OWL.clone()).size(px(size)).flex_shrink_0()
}

#[cfg(target_os = "linux")]
pub fn window_icon() -> Arc<image::RgbaImage> {
    Arc::new(decode(ICON))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_and_window_icon_keep_their_transparency_and_color() {
        let mark = decode(MARK);
        let tile = decode(ICON);
        assert_eq!(mark.dimensions(), (64, 64));
        assert_eq!(tile.dimensions(), (128, 128));
        assert_eq!(mark[(0, 0)][3], 0);
        assert_eq!(tile[(0, 0)][3], 0);
        assert_eq!(tile[(64, 10)].0, [43, 47, 58, 255]);
        for image in [mark, tile] {
            for rgba in [[77, 233, 204, 255], [84, 140, 252, 255], [11, 15, 28, 255]] {
                assert!(image.pixels().any(|pixel| pixel.0 == rgba));
            }
        }
    }
}
