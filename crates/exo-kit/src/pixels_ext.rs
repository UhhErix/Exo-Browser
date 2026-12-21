//! PNG helpers Exo's Rune fork had on `Pixels`, over upstream Rune's own decoder and readback.

use rune::Pixels;
use rune::image::ImageError;

/// `Pixels::from_png` and `Pixels::to_rgba8`, as the fork had them.
pub trait PixelsExt: Sized {
    /// Decodes a PNG into straight-alpha sRGB RGBA8 pixels.
    fn from_png(bytes: &[u8]) -> Result<Self, ImageError>;
    /// Straight-alpha sRGB RGBA8 pixels and their size; empty while nothing is set or decoded.
    fn to_rgba8(&self) -> (u32, u32, Vec<u8>);
}

impl PixelsExt for Pixels {
    fn from_png(bytes: &[u8]) -> Result<Self, ImageError> {
        let (w, h, rgba) = rune::image::png_rgba_bytes(bytes)
            .ok_or_else(|| ImageError("PNG decode failed".into()))?;
        Ok(Pixels::from_rgba(w, h, rgba))
    }

    fn to_rgba8(&self) -> (u32, u32, Vec<u8>) {
        self.to_rgba().unwrap_or_default()
    }
}
