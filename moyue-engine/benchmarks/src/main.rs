use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

use inkread_engine::{Document, Engine, LayoutSettings, Margins};
use inkread_platform::GrayBuffer;

#[cfg(all(feature = "rust", not(feature = "crengine")))]
fn create_engine(font: PathBuf, cache: PathBuf) -> inkread_engine::Result<Box<dyn Engine>> {
    use std::sync::Arc;

    use moyue_engine::{FontRegistry, MoyueEngine};

    let mut registry = FontRegistry::empty();
    registry.register_font_file(font, 0, Some("Songti SC"))?;
    Ok(Box::new(
        MoyueEngine::new(Arc::new(registry)).with_cache_dir(cache),
    ))
}

#[cfg(feature = "crengine")]
fn create_engine(font: PathBuf, cache: PathBuf) -> inkread_engine::Result<Box<dyn Engine>> {
    use inkread_engine::crengine::{configure_cache, CrengineEngine};

    configure_cache(&cache, 64 * 1024 * 1024)?;
    Ok(Box::new(CrengineEngine::new(vec![font])?))
}

fn render(document: &mut dyn Document, scratch: &mut GrayBuffer) -> inkread_engine::Result<()> {
    document.render_page(0, scratch)?;
    assert!(scratch.pixels().iter().any(|&pixel| pixel < 192));
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    // End a separate process at a phase boundary so wait_rss.py can read its peak.
    let stop = std::env::var("MOYUE_BENCH_STOP_AFTER").unwrap_or_else(|_| "catchup_render".into());
    if !matches!(stop.as_str(), "init" | "open" | "reflow" | "catchup_render") {
        return Err("invalid MOYUE_BENCH_STOP_AFTER phase".into());
    }
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [book, font, cache] = args.as_slice() else {
        return Err("usage: moyue-engine-compare BOOK FONT EMPTY_CACHE_DIR".into());
    };
    if cache.read_dir()?.next().is_some() {
        return Err("provide an empty cache directory".into());
    }
    let backend = if cfg!(feature = "crengine") {
        "crengine"
    } else {
        "rust"
    };
    let size = (1264, 1680);
    let mut scratch = GrayBuffer::new(size.0, size.1);
    let mut layout = LayoutSettings {
        font_face: "Songti SC".into(),
        font_size_px: 22,
        line_spacing_percent: 140,
        dpi: 96,
        margins: Margins {
            left: 48,
            right: 48,
            top: 40,
            bottom: 40,
        },
        ..Default::default()
    };

    let cold_start = Instant::now();
    let engine = create_engine(font.clone(), cache.clone())?;
    let start = Instant::now();
    let setup = start.duration_since(cold_start);
    if stop == "init" {
        return Ok(());
    }
    let mut doc = engine.open(book, size, &layout)?;
    render(&mut *doc, &mut scratch)?;
    let first_frame = Instant::now();
    assert!(!doc.opened_from_cache());
    let open = first_frame.duration_since(start);
    let cold = first_frame.duration_since(cold_start);
    if stop == "open" {
        return Ok(());
    }

    let partial = doc.can_partial_rerender();
    if partial {
        doc.enable_partial_rerender(true)?;
    }
    layout.font_size_px = 31;
    layout.line_spacing_percent = 167;
    let start = Instant::now();
    doc.set_layout(&layout)?;
    render(&mut *doc, &mut scratch)?;
    let reflow = start.elapsed();
    let deferred = doc.is_rerender_delayed();
    if stop == "reflow" {
        return Ok(());
    }

    let start = Instant::now();
    doc.catchup_render()?;
    let catchup = start.elapsed();
    assert!(!doc.is_rerender_delayed());
    let pages = doc.page_count();
    assert!(pages > 1);
    println!(
        "backend={backend} bytes={} setup_ms={:.3} open_ms={:.3} cold_ms={:.3} reflow_ms={:.3} catchup_ms={:.3} partial={partial} deferred={deferred} pages={pages}",
        book.metadata()?.len(), setup.as_secs_f64() * 1000.0, open.as_secs_f64() * 1000.0,
        cold.as_secs_f64() * 1000.0, reflow.as_secs_f64() * 1000.0,
        catchup.as_secs_f64() * 1000.0
    );
    Ok(())
}
