//! The faces a page is drawn in, and the SIMD level it is painted at.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};

use crate::Level;

/// The detected level, narrowed to the one `simd` names, which the CPU must have.
pub fn level(simd: Option<&str>) -> Result<Level, String> {
    let detected = Level::new();
    match simd {
        None => Ok(detected),
        Some("avx2") => detected.as_avx2().map(Level::Avx2).ok_or_else(|| "this CPU has no AVX2".into()),
        Some("sse4.2") => detected.as_sse4_2().map(Level::Sse4_2).ok_or_else(|| "this CPU has no SSE4.2".into()),
        Some(other) => Err(format!("no SIMD level {other:?}: avx2 or sse4.2")),
    }
}

/// Every `.ttf` in `dir`, registered in name order, with the generic families named for DejaVu's.
/// Refused if no face parses or a family the page's generics need is missing: either would draw
/// its text in nothing, with every box and gradient still there.
pub fn fonts(dir: &str) -> Result<FontContext, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read {dir}: {e}"))?;
    let mut faces: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|x| x == "ttf"))
        .collect();
    faces.sort();
    if faces.is_empty() {
        return Err(format!("no face in {dir}"));
    }
    let mut ctx = FontContext {
        collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }),
        source_cache: SourceCache::new_shared(),
    };
    let mut families = 0;
    for face in &faces {
        let bytes = fs::read(face).map_err(|e| format!("read {}: {e}", face.display()))?;
        families += ctx.collection.register_fonts(Blob::new(Arc::new(bytes)), None).len();
    }
    if families == 0 {
        return Err(format!("no face in {dir} parses"));
    }
    for &generic in GenericFamily::all() {
        let name = match generic {
            GenericFamily::Serif | GenericFamily::UiSerif => "DejaVu Serif",
            GenericFamily::Monospace | GenericFamily::UiMonospace => "DejaVu Sans Mono",
            _ => "DejaVu Sans",
        };
        let family = ctx.collection.family_id(name).ok_or_else(|| format!("no {name} in {dir}"))?;
        ctx.collection.set_generic_families(generic, [family].into_iter());
    }
    Ok(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");

    /// A fresh directory holding `files`, named for its test.
    fn faces(name: &str, files: &[(&str, &[u8])]) -> String {
        let dir = std::env::temp_dir().join(format!("blitz-render-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (file, bytes) in files {
            fs::write(dir.join(file), bytes).unwrap();
        }
        dir.display().to_string()
    }

    /// **Faces that would draw the page's text in nothing are refused**: a `.ttf` that parses as no
    /// face, and faces lacking a family the generics need. The faces the image ships pass.
    #[test]
    fn faces_that_draw_no_text_are_refused() {
        let junk = faces("junk", &[("x.ttf", &[0x5a; 4096])]);
        assert_eq!(fonts(&junk).err(), Some(format!("no face in {junk} parses")));
        let sans = fs::read(format!("{ASSETS}/DejaVuSans.ttf")).unwrap();
        let alone = faces("alone", &[("DejaVuSans.ttf", &sans)]);
        assert_eq!(fonts(&alone).err(), Some(format!("no DejaVu Serif in {alone}")));
        assert!(fonts(ASSETS).is_ok());
    }
}
