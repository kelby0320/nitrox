use std::fs;
use std::path::{Path, PathBuf};

use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::net::Url;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;

use super::*;

const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");

/// Text and a gradient, so a picture holds the colours [`render`] asks of one.
const INKED: &str =
    "<p>Text in DejaVu Sans.</p><div style='height:40px;background:conic-gradient(red,lime,blue,red)'></div>";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("libpage-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn level() -> Level {
    crate::level(None).unwrap()
}

/// The RGB of the pixel at `x`, `y` of RGBA `pixels` `width` wide.
fn at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    let i = (y * width + x) as usize * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn png(path: &Path, rgb: [u8; 3]) {
    sized_png(path, rgb, 16, 16);
}

fn sized_png(path: &Path, rgb: [u8; 3], width: u32, height: u32) {
    let mut encoder = png::Encoder::new(fs::File::create(path).unwrap(), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&rgb.repeat((width * height) as usize)).unwrap();
}

/// **`file:` and `data:` are read here, and any other scheme is left to the caller.**
#[test]
fn file_and_data_urls_are_read_and_others_left() {
    let dir = scratch("local");
    fs::write(dir.join("a b.txt"), "beside").unwrap();
    let url = |s: &str| Url::parse(s).unwrap();
    let file = url(&format!("file://{}/a%20b.txt", dir.display()));
    assert_eq!(local(&file), Some(Ok(b"beside".to_vec())));
    let missing = local(&url(&format!("file://{}/gone", dir.display()))).unwrap();
    assert!(missing.is_err_and(|why| why.contains("gone")));
    assert_eq!(local(&url("data:text/plain,hi%20there")), Some(Ok(b"hi there".to_vec())));
    assert_eq!(local(&url("data:;base64,aGk=")), Some(Ok(b"hi".to_vec())));
    assert_eq!(local(&url("https://example.com/")), None);
}

/// **A local URL's type is a `data:` URL's own, or a file's by its extension**, text by default.
#[test]
fn a_local_urls_type_is_its_own_or_its_extensions() {
    let kind = |s: &str| kind(&Url::parse(s).unwrap());
    assert_eq!(kind("data:image/png;base64,AA==").as_deref(), Some("image/png"));
    assert_eq!(kind("data:,x").as_deref(), Some("text/plain;charset=US-ASCII"));
    assert_eq!(kind("file:///a/b.HTML").as_deref(), Some("text/html"));
    assert_eq!(kind("file:///a/b.jpeg").as_deref(), Some("image/jpeg"));
    assert_eq!(kind("file:///a/b.webp").as_deref(), Some("image/webp"));
    assert_eq!(kind("file:///a/notes").as_deref(), Some("text/plain"));
    assert_eq!(kind("https://example.com/a.png"), None);
}

/// **A page reads its stylesheet and its image from beside it**, each drawn where it says.
#[test]
fn a_page_reads_its_stylesheet_and_image_beside_it() {
    let dir = scratch("beside");
    let css = "body { background: rgb(200, 30, 40); margin: 0 }\n\
               .late { position: absolute; left: 150px; top: 100px; width: 16px; height: 16px; \
               background-image: url(late.png) }";
    fs::write(dir.join("style.css"), css).unwrap();
    png(&dir.join("dot.png"), [10, 200, 30]);
    png(&dir.join("late.png"), [40, 50, 220]);
    let html = format!(
        "<html><head><link rel=stylesheet href=style.css></head><body>{INKED}\
         <img src=dot.png style='position:absolute;left:100px;top:100px'><div class=late></div></body></html>"
    );
    let url = format!("file://{}/page.html", dir.display());
    let page = Page { url: Some(&url), size: (300, 200), ..Page::new(&html) };
    let picture = render(&page, ASSETS, level()).unwrap();
    assert_eq!(at(&picture.pixels, 300, 5, 190), [200, 30, 40], "the stylesheet's background");
    assert_eq!(at(&picture.pixels, 300, 108, 108), [10, 200, 30], "the image");
    assert_eq!(at(&picture.pixels, 300, 158, 108), [40, 50, 220], "the image only the stylesheet names");
    let unread = render(&Page { url: None, ..page }, ASSETS, level()).unwrap();
    assert_eq!(at(&unread.pixels, 300, 5, 190), [255, 255, 255], "no URL, nothing read");
}

/// **A page scrolled down is the same page, shifted up**, row for row.
#[test]
fn a_page_scrolled_is_the_page_shifted_up() {
    let block = |i: u8| format!("<div style='height:50px;background:rgb({},90,{})'></div>", i * 20, 240 - i * 20);
    let (above, below): (String, String) = ((0..2).map(block).collect(), (2..12).map(block).collect());
    let html = format!("<body style='margin:0'>{above}{INKED}{below}</body>");
    let tall = render(&Page { size: (300, 300), ..Page::new(&html) }, ASSETS, level()).unwrap();
    let scrolled = render(&Page { size: (300, 200), scroll: 100.0, ..Page::new(&html) }, ASSETS, level()).unwrap();
    let row = 300 * 4;
    assert_eq!(scrolled.pixels, tall.pixels[100 * row..300 * row], "rows 100 to 300, at the top");
    let top = render(&Page { size: (300, 200), ..Page::new(&html) }, ASSETS, level()).unwrap();
    assert_ne!(scrolled.pixels, top.pixels);
}

/// **A painter kept between frames paints as a fresh one does**, at each size it is given.
#[test]
fn a_painter_kept_between_frames_paints_as_a_fresh_one() {
    let html = format!("<body>{INKED}</body>");
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            viewport: Some(Viewport::new(300, 200, 1.0, ColorScheme::Light)),
            font_ctx: Some(fonts(ASSETS).unwrap()),
            ..Default::default()
        },
    );
    let base = doc.as_mut();
    base.resolve_frame(Timestamp::ZERO);
    let mut kept = Painter::new(level());
    let first = kept.paint(base, 300, 200).to_vec();
    assert_eq!(kept.paint(base, 200, 100), Painter::new(level()).paint(base, 200, 100));
    let again = kept.paint(base, 300, 200).to_vec();
    assert_eq!(again, Painter::new(level()).paint(base, 300, 200));
    assert_eq!(first, again);
    assert!(extent(base).1 >= 40.0, "{:?}", extent(base));
}

const RED: [u8; 3] = [200, 40, 40];
const GREEN: [u8; 3] = [30, 180, 60];
const BLUE: [u8; 3] = [40, 60, 200];
const WHITE: [u8; 3] = [255, 255, 255];

/// `body` rendered 400 by 300 beside 40-pixel squares `r.png`, `g.png` and `b.png`, the colours
/// [`render`] asks of a picture below row 200.
fn squares(name: &str, body: &str) -> Vec<u8> {
    let dir = scratch(name);
    for (file, rgb) in [("r.png", RED), ("g.png", GREEN), ("b.png", BLUE)] {
        sized_png(&dir.join(file), rgb, 40, 40);
    }
    let html = format!(
        "<body style='margin:0;font:16px sans-serif'>{body}\
         <div style='position:absolute;top:200px;width:400px'>{INKED}</div></body>"
    );
    let url = format!("file://{}/page.html", dir.display());
    render(&Page { url: Some(&url), size: (400, 300), ..Page::new(&html) }, ASSETS, level()).unwrap().pixels
}

/// `html` parsed and laid out 400 by 300, naming no resource.
fn laid_out(html: &str) -> HtmlDocument {
    let config = DocumentConfig {
        viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
        font_ctx: Some(fonts(ASSETS).unwrap()),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(html, config);
    doc.as_mut().resolve_frame(Timestamp::ZERO);
    doc
}

/// `inner` placed at `x`, `y` on the page.
fn placed(x: u32, y: u32, inner: &str) -> String {
    format!("<div style='position:absolute;left:{x}px;top:{y}px'>{inner}</div>")
}

/// **What a table box holds that is not a row or a cell is drawn** (CSS 2.1 § 17.2.1): an image,
/// an image in a span, a block, and text, each wrapped in an anonymous row and cell; an image in a
/// row, in a row group, and in a `display: contents` box.
#[test]
fn a_table_boxs_loose_children_are_drawn() {
    let table = |inner: &str| format!("<div style='display:table'>{inner}</div>");
    let body = [
        placed(0, 0, &table("<img src=r.png style='display:block'>")),
        placed(60, 0, &table("<span><img src=g.png></span>")),
        placed(120, 0, &table("<div style='width:40px;height:40px;background:rgb(40,60,200)'></div>")),
        placed(180, 0, "<div style='display:table;font:40px/1 sans-serif'>HH</div>"),
        placed(0, 100, &table("<div style='display:table-row'><img src=r.png style='display:block'></div>")),
        placed(60, 100, &table("<div style='display:table-row-group'><img src=g.png style='display:block'></div>")),
        placed(120, 100, &table("<div style='display:contents'><img src=b.png style='display:block'></div>")),
    ]
    .concat();
    let pixels = squares("loose", &body);
    assert_eq!(at(&pixels, 400, 20, 20), RED, "an image");
    assert_eq!(at(&pixels, 400, 80, 20), GREEN, "an image in a span");
    assert_eq!(at(&pixels, 400, 140, 20), BLUE, "a block");
    let inked = (180..260).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| at(&pixels, 400, x, y)[0] < 100);
    assert!(inked.count() > 100, "text");
    assert_eq!(at(&pixels, 400, 20, 120), RED, "an image in a row");
    assert_eq!(at(&pixels, 400, 80, 120), GREEN, "an image in a row group");
    assert_eq!(at(&pixels, 400, 140, 120), BLUE, "an image in a display: contents box");
}

/// **A run of loose children shares one anonymous cell, and a real cell ends it**: in a table 50
/// pixels wide, two images in one run, a hidden span between them, wrap in their cell, and the
/// cell after them is beside it. A cell with no row has an anonymous one before the real row after
/// it, and white space between cells makes none.
#[test]
fn a_run_shares_one_cell_and_a_real_cell_ends_it() {
    let cell = |file: &str| format!("<div style='display:table-cell'><img src={file} style='display:block'></div>");
    let body = [
        placed(
            0,
            0,
            &format!(
                "<div style='display:table;width:50px;line-height:0'><img src=r.png><span style='display:none'>\
             </span> <img src=g.png>{}</div>",
                cell("b.png")
            ),
        ),
        placed(
            0,
            100,
            &format!(
                "<div style='display:table;border-spacing:0'>{}<div style='display:table-row'>{}</div></div>",
                cell("r.png"),
                cell("g.png")
            ),
        ),
        placed(
            200,
            0,
            &format!("<div style='display:table;border-spacing:10px'>{} {}</div>", cell("r.png"), cell("g.png")),
        ),
    ]
    .concat();
    let pixels = squares("run", &body);
    assert_eq!(at(&pixels, 400, 20, 20), RED, "the run's first image");
    assert_eq!(at(&pixels, 400, 20, 60), GREEN, "its second, wrapped below it in the one cell");
    assert_eq!(at(&pixels, 400, 60, 20), BLUE, "the real cell, beside the run's");
    assert_eq!(at(&pixels, 400, 20, 120), RED, "a cell with no row");
    assert_eq!(at(&pixels, 400, 20, 160), GREEN, "the real row's, below it");
    assert_eq!(at(&pixels, 400, 265, 30), GREEN, "the second cell, one spacing after the first");
}

/// **A caption is drawn on its side of the rows, as wide as the table, which its line does not
/// widen**: Wikipedia's thumbnail, a figure whose image is in a block and whose caption is below
/// it, and the same with the caption above. The image's link is hit where the image is drawn.
#[test]
fn a_caption_sits_on_its_side_and_never_widens_its_table() {
    let figure = |side: &str| {
        format!(
            "<figure style='display:table;float:right;margin:0;border-collapse:collapse;line-height:0'>\
             <a href=x id=link style='display:block'><img src=r.png id=image></a>\
             <figcaption style='display:table-caption;caption-side:{side};padding:4px;line-height:20px;\
             background:rgb(40,60,200);color:rgb(40,60,200)'>a b c d e f g h</figcaption>\
             </figure>"
        )
    };
    let rows = |pixels: &[u8], x: u32, rgb: [u8; 3]| {
        (0..190).filter(move |&y| at(pixels, 400, x, y) == rgb).collect::<Vec<_>>()
    };
    for side in ["bottom", "top"] {
        let pixels = squares(side, &figure(side));
        let (image, caption) = (rows(&pixels, 380, RED), rows(&pixels, 362, BLUE));
        assert_eq!(image.len(), 40, "{side}: the image, at the right");
        assert!(caption.len() > 40, "{side}: the caption, wrapped to the image's width: {caption:?}");
        let (first, last) = (caption[0], caption[caption.len() - 1]);
        match side {
            "bottom" => assert!(image[39] < first, "the caption below the image, from row {first}"),
            _ => assert!(last < image[0], "the caption above the image, to row {last}"),
        }
        assert!(rows(&pixels, 355, WHITE).len() == 190, "{side}: the figure no wider than its image");
    }

    let doc = laid_out(&format!(
        "<body style='margin:0'>{}</body>",
        figure("bottom").replace("<img", "<img width=40 height=40")
    ));
    let image = doc.as_ref().query_selector("#image").unwrap().unwrap();
    let link = doc.as_ref().query_selector("#link").unwrap().unwrap();
    let hit = doc.as_ref().hit(380.0, 20.0).map(|hit| hit.node_id);
    assert!(hit == Some(image) || hit == Some(link), "the image or its link, not {hit:?}");
}

/// **A table's caption is above its rows**: inside the table's border in the separated borders
/// model, and outside the borders around the rows in the collapsed one. A cell made for loose
/// children gives the collapsed model no border.
#[test]
fn a_tables_caption_is_above_its_rows_and_its_borders_around_them() {
    let caption = "<caption style='height:20px;background:rgb(40,60,200)'></caption>";
    let body = [
        placed(0, 0, &format!(
            "<table style='border-collapse:collapse'>{caption}\
             <tr><td style='border:4px solid rgb(0,0,0);padding:0'><img src=g.png style='display:block'></td></tr></table>"
        )),
        placed(100, 0, &format!(
            "<table style='border:4px solid rgb(0,0,0);border-spacing:0'>{caption}\
             <tr><td style='padding:0'><img src=g.png style='display:block'></td></tr></table>"
        )),
        placed(200, 0, "<div style='display:table;border-collapse:collapse;line-height:0'><img src=r.png>\
             <div style='display:table-cell;border:4px solid rgb(0,0,0)'><img src=g.png style='display:block'></div></div>"),
    ]
    .concat();
    let pixels = squares("caption", &body);
    assert_eq!(at(&pixels, 400, 20, 10), BLUE, "collapsed: the caption");
    assert_eq!(at(&pixels, 400, 20, 22), [0, 0, 0], "the cell's top border, below it");
    assert_eq!(at(&pixels, 400, 20, 44), GREEN, "the cell");
    assert_eq!(at(&pixels, 400, 120, 2), [0, 0, 0], "separated: the table's top border");
    assert_eq!(at(&pixels, 400, 120, 10), BLUE, "the caption, inside it");
    assert_eq!(at(&pixels, 400, 120, 44), GREEN, "the cell");
    assert_eq!(at(&pixels, 400, 270, 1), [0, 0, 0], "the real cell's border, after an anonymous cell");
}

/// **A height a table is given holds its captions too**: as a flex item 100 pixels tall, its
/// caption and its row share the 100.
#[test]
fn a_height_given_a_table_holds_its_captions() {
    let body = "<div style='display:flex;flex-direction:column;height:100px'>\
                <table style='flex:1;border-spacing:0'><caption style='height:20px;background:rgb(40,60,200)'></caption>\
                <tr><td style='padding:0;background:rgb(30,180,60)'></td></tr></table></div>";
    let pixels = squares("given", body);
    assert_eq!(at(&pixels, 400, 2, 10), BLUE, "the caption");
    assert_eq!(at(&pixels, 400, 2, 95), GREEN, "the row, to the height's end");
    assert_eq!(at(&pixels, 400, 2, 105), WHITE, "nothing past it");
}

/// **A positioned box in a caption, or in a cell below one, is placed where it would have been**:
/// its static position moves with the caption, and with the rows below it.
#[test]
fn a_positioned_box_in_a_caption_or_below_one_is_placed() {
    let absolute =
        |file: &str| format!("<span style='position:absolute'><img src={file} style='display:block'></span>");
    let body = placed(
        0,
        0,
        &format!(
            "<table style='border-spacing:0'><caption style='height:60px;padding-top:10px'>{}</caption>\
             <tr><td style='padding:0;width:40px;height:40px'>{}</td></tr></table>",
            absolute("r.png"),
            absolute("g.png")
        ),
    );
    let pixels = squares("positioned", &body);
    assert_eq!(at(&pixels, 400, 20, 30), RED, "in the caption, below its padding");
    assert_eq!(at(&pixels, 400, 20, 90), GREEN, "in the cell, below the caption");
}

/// **An image not drawn keeps the size its width and height give**, both or neither: one never
/// read, `height: auto` as Wikipedia styles its pictures, keeps 30 pixels for itself, and one with
/// a width alone keeps none.
#[test]
fn an_image_not_drawn_keeps_its_width_and_height() {
    let block = "<div style='width:40px;height:20px;background:rgb(40,60,200)'></div>";
    let body = [
        placed(0, 0, &format!("<img src=missing.png width=40 height=30 style='display:block;height:auto'>{block}")),
        placed(100, 0, &format!("<img src=missing.png width=40 style='display:block;height:auto'>{block}")),
    ]
    .concat();
    let pixels = squares("missing", &body);
    assert_eq!(at(&pixels, 400, 20, 25), WHITE, "the image's place");
    assert_eq!(at(&pixels, 400, 20, 40), BLUE, "the block, below it");
    assert_eq!(at(&pixels, 400, 120, 10), BLUE, "the block, with no place kept above it");
}

/// **A table built again and again keeps no anonymous box of an earlier build**: each build as an
/// inline table holds as many nodes as the one before, and each as a block-level table too.
#[test]
fn a_table_rebuilt_keeps_no_earlier_anonymous_box() {
    let mut doc = laid_out(
        "<body><div id=t style='display:table'>loose <b>text</b><div style='display:table-cell'>cell</div>\
         and more</div><table><caption>caption</caption><tr><td>cell</td></tr></table></body>",
    );
    let table = doc.as_ref().query_selector("#t").unwrap().unwrap();
    let mut counts = Vec::new();
    for display in ["inline-table", "table"].repeat(3) {
        doc.as_mut().mutate().set_style_property(table, "display", display);
        doc.as_mut().resolve_frame(Timestamp::ZERO);
        counts.push(doc.as_ref().tree().len());
    }
    assert!(counts.windows(3).all(|w| w[0] == w[2]), "nodes after each build, as inline-table then table: {counts:?}");
}

/// The children of the element `selector` names as its layout lays them out.
fn layout_children(doc: &HtmlDocument, selector: &str) -> Vec<blitz_traits::node_id::NodeId> {
    let id = doc.as_ref().query_selector(selector).unwrap().unwrap();
    let children = doc.as_ref().get_node(id).unwrap().layout_children.borrow();
    children.iter().flatten().copied().collect()
}

/// **Width and height attributes HTML refuses give an image no size**: `inf`, a negative, a
/// percentage and a zero keep no place for an image never read, and the page is drawn; a canvas
/// whose width is refused takes its default. One given a width alone by its style takes its height by the
/// attributes' ratio.
#[test]
fn refused_width_and_height_attributes_give_no_size() {
    let block = "<div style='width:40px;height:20px;background:rgb(40,60,200)'></div>";
    let image = |x: u32, attrs: &str, style: &str| {
        placed(x, 0, &format!("<img src=missing.png {attrs} style='display:block;height:auto;{style}'>{block}"))
    };
    let body = [
        image(0, "width=inf height=30", ""),
        image(50, "width=40 height=inf", ""),
        image(100, "width=-40 height=30", ""),
        image(150, "width=40 height=50%", ""),
        image(300, "width=0 height=30", ""),
        image(200, "width=40 height=30", "width:20px"),
        placed(250, 0, &format!("<canvas width=inf height=20 style='display:block'></canvas>{block}")),
    ]
    .concat();
    let pixels = squares("refused", &body);
    for x in [20, 70, 120, 170, 320] {
        assert_eq!(at(&pixels, 400, x, 10), BLUE, "no place kept at {x}");
    }
    assert_eq!(at(&pixels, 400, 210, 10), WHITE, "a 20 by 15 place");
    assert_eq!(at(&pixels, 400, 210, 20), BLUE, "the block below it");
    assert_eq!(at(&pixels, 400, 270, 30), BLUE, "the block below a 20 pixel canvas");
}

/// **A table's own height is its rows', and a caption is added to it**, as CSS 2.1 § 17.4 has it:
/// a table 100 pixels tall with a 20 pixel caption is 120 tall in a block.
#[test]
fn a_tables_own_height_is_its_rows_and_its_caption_is_added() {
    let body = "<table style='height:100px;border-spacing:0'><caption style='height:20px;background:rgb(40,60,200)'>\
                </caption><tr><td style='padding:0;width:40px;background:rgb(30,180,60)'></td></tr></table>";
    let pixels = squares("own", body);
    assert_eq!(at(&pixels, 400, 2, 10), BLUE, "the caption");
    assert_eq!(at(&pixels, 400, 2, 115), GREEN, "the rows, 100 tall below it");
    assert_eq!(at(&pixels, 400, 2, 125), WHITE, "nothing past them");
}

/// **A restyle that builds no box keeps a table's anonymous boxes, and restyles them from the box
/// they were made in**: a colour given the table reaches its loose text with the same anonymous
/// cell, and loose text in a row keeps the row's colour.
#[test]
fn a_restyle_keeps_a_tables_anonymous_boxes_and_their_inheritance() {
    let mut doc = laid_out(
        "<body style='margin:0;font:40px/1 sans-serif'><div id=t style='display:table'>HH</div>\
         <div id=r style='display:table'><div style='display:table-row;color:rgb(30,180,60)'>HH</div></div></body>",
    );
    let (before, row_before) = (layout_children(&doc, "#t"), layout_children(&doc, "#r"));
    for (selector, property, value) in [("#t", "color", "rgb(200,40,40)"), ("#r", "background-color", "white")] {
        let id = doc.as_ref().query_selector(selector).unwrap().unwrap();
        doc.as_mut().mutate().set_style_property(id, property, value);
    }
    doc.as_mut().resolve_frame(Timestamp::ZERO);
    assert_eq!((layout_children(&doc, "#t"), layout_children(&doc, "#r")), (before, row_before), "the same cells");
    let pixels = Painter::new(level()).paint(doc.as_mut(), 400, 300).to_vec();
    let ink = |rows: std::ops::Range<u32>| {
        let pixels = &pixels;
        rows.flat_map(move |y| (0..80).map(move |x| at(pixels, 400, x, y))).filter(|p| *p != WHITE).collect::<Vec<_>>()
    };
    let (red, green) = (ink(0..40), ink(40..80));
    assert!(red.iter().any(|p| p[0] > 150 && p[1] < 80), "the table's text in its new colour");
    assert!(green.iter().any(|p| p[1] > 150 && p[0] < 80), "the row's text in the row's colour");
}

/// **A selection from text in an anonymous cell reads**, and outlives a restyle in the table.
#[test]
fn a_selection_from_an_anonymous_cell_reads() {
    let mut doc =
        laid_out("<body><div id=t style='display:table'>loose <b id=b>text</b></div><p id=p>after</p></body>");
    let cell = layout_children(&doc, "#t")[0];
    let p = doc.as_ref().query_selector("#p").unwrap().unwrap();
    doc.as_mut().set_text_selection(cell, 0, p, 5);
    assert_eq!(doc.as_ref().get_selected_text().as_deref(), Some("loose text after"));
    let b = doc.as_ref().query_selector("#b").unwrap().unwrap();
    doc.as_mut().mutate().set_style_property(b, "font-style", "italic");
    doc.as_mut().resolve_frame(Timestamp::ZERO);
    assert_eq!(doc.as_ref().get_selected_text().as_deref(), Some("loose text after"), "after a restyle");
}

/// **Captions on both sides of a table each keep their side**: above, the rows, below.
#[test]
fn captions_on_both_sides_keep_their_sides() {
    let body = "<table style='border-spacing:0'>\
                <caption style='height:20px;background:rgb(40,60,200)'></caption>\
                <caption style='caption-side:bottom;height:20px;background:rgb(200,40,40)'></caption>\
                <tr><td style='padding:0'><img src=g.png style='display:block'></td></tr></table>";
    let pixels = squares("sides", body);
    let column: Vec<[u8; 3]> = [10, 40, 70, 90].iter().map(|&y| at(&pixels, 400, 20, y)).collect();
    assert_eq!(column, [BLUE, GREEN, RED, WHITE], "rows 10, 40, 70 and 90");
}

/// **A caption's border and padding are its layout's**, its background clipped to its content
/// box, and **its overflow is its own**: a block wider than the table reaches past it.
#[test]
fn a_captions_border_padding_and_overflow_are_kept() {
    let caption = "<caption style='border:4px solid rgb(0,0,0);padding:6px;background:rgb(40,60,200);\
                   background-clip:content-box;height:20px'><div style='width:300px;height:5px'></div></caption>";
    let html = format!(
        "<table id=t style='border-spacing:0'>{caption}<tr><td style='padding:0'><img src=g.png style='display:block'></td></tr></table>"
    );
    let pixels = squares("framed", &html);
    assert_eq!(at(&pixels, 400, 1, 1), [0, 0, 0], "its border");
    assert_eq!(at(&pixels, 400, 7, 7), WHITE, "its padding, unpainted");
    assert_eq!(at(&pixels, 400, 15, 15), BLUE, "its content box");
    let doc = laid_out(&format!("<body style='margin:0'>{}</body>", html.replace("<img", "<img width=40 height=40")));
    let caption = doc.as_ref().query_selector("caption").unwrap().unwrap();
    let overflow = doc.as_ref().get_node(caption).unwrap().final_layout().scrollable_overflow_rect;
    assert!(overflow.right() >= 300.0, "the caption's overflow reaches its wide block: {overflow:?}");
}

/// **An inline table's baseline is its first row's, below a caption above it**: its text sits on
/// the line's.
#[test]
fn an_inline_tables_baseline_is_below_its_caption() {
    let body = "<div style='font:40px/1 sans-serif'>HH<span style='display:inline-table'>\
                <span style='display:table-caption;height:30px'></span>\
                <span style='display:table-row'><span style='display:table-cell'>HH</span></span></span></div>";
    let pixels = squares("baseline", body);
    let inked_rows = |x: std::ops::Range<u32>| {
        let pixels = &pixels;
        (0..120).filter(move |&y| x.clone().any(|x| at(pixels, 400, x, y)[0] < 100)).collect::<Vec<_>>()
    };
    let (outside, inside) = (inked_rows(0..50), inked_rows(70..120));
    assert!(!outside.is_empty() && outside == inside, "on one baseline: {outside:?} and {inside:?}");
}

/// **What the walk sorts is placed as its kind says**: a positioned box makes no column and is
/// drawn where it is put; a box styled a caption in a row is a cell's content beside the row's
/// cell; and loose children after a real cell make a cell of their own after it.
#[test]
fn the_walk_places_each_kind_of_child() {
    let cell = |file: &str| format!("<div style='display:table-cell'><img src={file} style='display:block'></div>");
    let body = [
        placed(0, 0, &format!(
            "<div style='display:table;border-spacing:10px'><img src=r.png style='position:absolute;left:300px;top:0'>{}</div>",
            cell("g.png")
        )),
        placed(0, 100, &format!(
            "<div style='display:table;border-spacing:0'><div style='display:table-row'>{}\
             <div style='display:table-caption'><img src=b.png style='display:block'></div></div></div>",
            cell("g.png")
        )),
        placed(0, 150, &format!(
            "<div style='display:table;border-spacing:0;line-height:0'><img src=r.png>{}<img src=b.png></div>",
            cell("g.png")
        )),
    ]
    .concat();
    let pixels = squares("kinds", &body);
    assert_eq!(at(&pixels, 400, 320, 20), RED, "the positioned image, where it is put");
    assert_eq!(at(&pixels, 400, 15, 30), GREEN, "the cell, one spacing in: no column before it");
    assert_eq!(at(&pixels, 400, 20, 120), GREEN, "the row's cell");
    assert_eq!(at(&pixels, 400, 60, 120), BLUE, "the caption-styled box, beside it");
    let row: Vec<[u8; 3]> = [20, 60, 100].iter().map(|&x| at(&pixels, 400, x, 170)).collect();
    assert_eq!(row, [RED, GREEN, BLUE], "loose, cell, loose");
}

/// **A table's, a row group's and a row's `::before` and `::after` are drawn**, wrapped as their
/// loose children are; one styled a cell is a cell, its border the collapsed table's.
#[test]
fn a_table_boxs_pseudo_elements_are_drawn() {
    let style = "<style>.b::before, .a::after { content: ''; display: inline-block; width: 40px; height: 40px }\
                 .b::before { background: rgb(200,40,40) } .a::after { background: rgb(40,60,200) }\
                 .c::before { content: ''; display: table-cell; width: 20px; height: 20px; \
                 border: 4px solid rgb(0,0,0) }</style>";
    let body = [
        style.to_string(),
        placed(0, 0, "<div class=b style='display:table'></div>"),
        placed(60, 0, "<div style='display:table'><div class=a style='display:table-row-group'></div></div>"),
        placed(120, 0, "<div style='display:table'><div class='b a' style='display:table-row'></div></div>"),
        placed(0, 100, "<div class=c style='display:table;border-collapse:collapse'></div>"),
    ]
    .concat();
    let pixels = squares("pseudo", &body);
    assert_eq!(at(&pixels, 400, 20, 20), RED, "a table's ::before");
    assert_eq!(at(&pixels, 400, 80, 20), BLUE, "a row group's ::after");
    let row: Vec<[u8; 3]> = [140, 180].iter().map(|&x| at(&pixels, 400, x, 20)).collect();
    assert_eq!(row, [RED, BLUE], "a row's, in one cell");
    assert_eq!(at(&pixels, 400, 10, 101), [0, 0, 0], "a ::before cell's border, the collapsed table's");
}

/// **A picture of fewer than `COLOURS_MIN` colours is refused as drawn blank, and one of that
/// many is not**: flat boxes, each its own colour, on a white page.
#[test]
fn a_picture_of_too_few_colours_is_refused_at_the_floor() {
    use crate::render::COLOURS_MIN;
    let boxes = |n: usize| {
        let boxes: String = (0..n)
            .map(|i| format!("<div style='height:2px;background:rgb({},{},0)'></div>", i % 256, 255 - i % 256))
            .collect();
        format!("<html><body style='margin:0;background:#fff'>{boxes}</body></html>")
    };
    let render = |n| render(&Page::new(&boxes(n)), ASSETS, level());
    let below = render(COLOURS_MIN - 2).err().unwrap();
    assert!(below.contains("a page drawn blank"), "{below}");
    assert_eq!(render(COLOURS_MIN - 1).unwrap().colours, COLOURS_MIN);
}
