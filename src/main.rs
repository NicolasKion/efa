// Release builds on Windows are GUI apps, so no console window opens next to efa.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use efa::ui::{Efa, Hub, Role};
use gpui_kit::{AppContext, WindowBounds, WindowOptions, px, size};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some("--build-pack".as_ref()) {
        build_pack(args.next(), args.next());
    }
    efa::persist::move_old_data();
    efa::errors::install_panic_hook();
    efa::errors::queue_last_crash();
    efa::desktop::install();
    // An EFT file given on the command line is imported as a new fit. After `--edit` the fit
    // stays tied to the file: every change to it is written back, for the program that made
    // the file to pick up.
    let edit = first.as_deref() == Some("--edit".as_ref());
    let file = if edit { args.next() } else { first };
    if edit && file.is_none() {
        eprintln!("usage: efa --edit <fit.eft>");
        std::process::exit(2);
    }
    let import = file.as_ref().map(|path| {
        std::fs::read_to_string(path).unwrap_or_else(|e| {
            eprintln!("{}: {e}", PathBuf::from(path).display());
            std::process::exit(1);
        })
    });
    let edited = file.filter(|_| edit).map(PathBuf::from);

    gpui_kit::application()
        // The whole Lucide set, so any icon can be used, e.g. the overheat flame.
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            efa::ui::init_menus(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(1500.), px(900.)), cx)),
                app_id: Some("efa".into()),
                ..Default::default()
            };
            // Loading and the fits live in the hub, which every window shares.
            let hub = cx.new(|cx| Hub::new(import, edited, cx));
            gpui_kit::open_window(efa::ui::chrome::options(options), cx, move |window, cx| {
                cx.new(|cx| Efa::new(hub, Role::Main, window, cx))
            })
            .expect("the main window opens");
        });
}

/// `efa --build-pack <deimos dir> <out file>`: write the data pack and exit.
fn build_pack(dump: Option<OsString>, out: Option<OsString>) -> ! {
    let (Some(dump), Some(out)) = (dump, out) else {
        eprintln!("usage: efa --build-pack <deimos dir> <out file>");
        std::process::exit(2);
    };
    let start = std::time::Instant::now();
    match efa::pack::Pack::write(Path::new(&dump), Path::new(&out)) {
        Ok(size) => {
            println!(
                "wrote {} ({:.1} MB) in {:.1} s",
                Path::new(&out).display(),
                size as f64 / 1e6,
                start.elapsed().as_secs_f64()
            );
            std::process::exit(0);
        }
        Err(e) => {
            eprintln!("building the data pack: {e}");
            std::process::exit(1);
        }
    }
}
