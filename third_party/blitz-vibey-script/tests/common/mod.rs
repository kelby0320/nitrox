//! Nitrox: a document configuration with DejaVu, from the repository's `assets/fonts`, for the
//! tests that lay text out: upstream's take the system's fonts, which the ports leave off.

use std::sync::Arc;

use blitz_dom::DocumentConfig;
use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};

/// `DocumentConfig::default()`, with DejaVu Sans for every generic family.
pub fn config() -> DocumentConfig {
    DocumentConfig {
        font_ctx: Some(fonts()),
        ..Default::default()
    }
}

fn fonts() -> FontContext {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");
    let mut ctx = FontContext {
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
        source_cache: SourceCache::new_shared(),
    };
    let mut faces: Vec<_> = std::fs::read_dir(dir)
        .expect("assets/fonts")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|x| x == "ttf"))
        .collect();
    faces.sort();
    for face in faces {
        let bytes = std::fs::read(face).unwrap();
        ctx.collection
            .register_fonts(Blob::new(Arc::new(bytes)), None);
    }
    let sans = ctx
        .collection
        .family_id("DejaVu Sans")
        .expect("DejaVu Sans");
    for &generic in GenericFamily::all() {
        ctx.collection
            .set_generic_families(generic, [sans].into_iter());
    }
    ctx
}
