//! **Blitz as the ports configure it**: the faces a page is drawn in, the SIMD level it is painted
//! at, a document painted to RGBA pixels, and what a page names by `file:` or `data:`. `blitz-render`
//! and `nxweb` take it, so a page `nxweb` shows and the host's render of it share one painter.

mod faces;
mod local;
mod paint;
mod render;
#[cfg(feature = "scripts")]
mod scripts;

pub use blitz_dom;
pub use blitz_html;
pub use blitz_traits;
pub use faces::{fonts, level};
pub use fearless_simd::Level;
pub use local::{Files, kind, local};
pub use paint::{Painter, extent};
pub use render::{HEIGHT, Input, Page, Picture, TIMERS_MAX, TIMERS_WITHIN, WIDTH, render};
#[cfg(feature = "scripts")]
pub use scripts::{FilesFetcher, LIMIT, click, in_turn, scripted, typed};
#[cfg(feature = "scripts")]
pub use {blitz_vibey_script, keyboard_types};

#[cfg(all(test, feature = "scripts"))]
mod scripted_tests;
#[cfg(test)]
mod tests;

/// The rows a band of a picture's hashes covers.
pub const BAND_ROWS: usize = 64;

/// The FNV-1a hash of `bytes`.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, b| (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// A hash for each band of [`BAND_ROWS`] rows of RGBA `pixels` `width` wide, so a difference says
/// where it is.
pub fn bands(pixels: &[u8], width: u32) -> Vec<u16> {
    pixels.chunks(width as usize * 4 * BAND_ROWS).map(|band| fnv1a(band) as u16).collect()
}
