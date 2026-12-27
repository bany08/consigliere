#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod check;
mod clip;
mod convert;
mod cover;
mod dup;
mod fields;
mod files;
mod filter;
mod i18n;
mod id3v2;
mod library;
mod lists;
mod mask;
mod mcp;
mod offers;
mod online;
mod quiz;
mod settings;
mod share;
mod tags;
mod tail;
mod text;
mod ui;
mod undo;
mod vars;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui;

/// Frames drawn before the picture is taken, so that lists and pictures are loaded.
const FRAMES: u32 = 120;

/// Runs the program normally and saves one picture of the window.
struct Shot {
    app: app::App,
    file: PathBuf,
    /// Area to show, empty for the normal start.
    page: String,
    frame: u32,
    picture: Option<Receiver<Arc<egui::ColorImage>>>,
    result: Arc<std::sync::Mutex<Option<String>>>,
}

impl Shot {
    /// Goes to the wanted area and lets it load.
    fn show_page(&mut self, ctx: &egui::Context) {
        use app::{ConvertState, Dialog, Page, RightTab};
        use text::{Case, Step, Task};
        let a = &mut self.app;
        match std::mem::take(&mut self.page).as_str() {
            "restructure" => {
                a.page = Page::Restructure;
                a.plan(ctx);
            }
            "duplicates" => {
                a.page = Page::Duplicates;
                a.find_duplicates(ctx);
            }
            "library" => {
                a.page = Page::Library;
                a.library_import(ctx, a.s.folder.clone());
                self.page = "details".into();
            }
            page @ ("applied" | "preview") => {
                if page == "preview" {
                    self.page = "preview window".into();
                }
                for (f, v) in [(fields::TITLE, "%F3%"), (fields::ALBUM_ARTIST, "%A%")] {
                    a.s.template[f] = settings::TemplateLine { value: v.into(), on: true };
                }
                a.s.rename_on = true;
                a.apply_template();
            }
            "preview window" => a.dialog = Some(Dialog::Preview { lines: a.preview_lines(app::What::Both), what: app::What::Both }),
            page @ ("clips" | "quiz") => {
                a.s.clips.online = page == "quiz";
                a.page = Page::Clips;
                a.mark_clips(true);
                a.films_from_albums();
            }
            "details" => {
                a.libs.selected.insert(7);
            }
            "quick" => a.right = RightTab::Quick,
            "online" => a.right = RightTab::Online,
            "editor" => a.open_editor(0, 0),
            "pictures" => a.open_editor(0, 4),
            "compare" => a.open_editor(0, 6),
            "lookup" => a.look_up(ctx, 0),
            "check" => {
                a.open_check(&a.active());
                let paths: Vec<PathBuf> = a.rows.iter().map(|r| r.data.path.clone()).collect();
                a.check_songs(ctx, &paths);
            }
            page @ ("ideas" | "ideas song") => {
                a.show_example();
                if page == "ideas song" {
                    a.look_up(ctx, 1);
                }
            }
            "claude" => a.dialog = Some(Dialog::Claude(None)),
            "options" => a.dialog = Some(Dialog::Options(0)),
            "tags" => a.dialog = Some(Dialog::Options(3)),
            "columns" => a.dialog = Some(Dialog::Columns),
            "workflow" => {
                let task = |step| Task { active: true, step, fields: Vec::new() };
                a.s.workflow = vec![task(Step::Matrix { table: "_; ".into() }), task(Step::Case { case: Case::Proper })];
                a.dialog = Some(Dialog::Workflow);
            }
            "convert" => {
                let queue = a.rows.iter().map(|r| r.data.path.clone()).collect();
                a.dialog = Some(Dialog::Convert(ConvertState { preset: 0, folder: None, queue, log: Vec::new(), edit: true }));
            }
            _ => {}
        }
    }
}

impl eframe::App for Shot {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.logic(ctx, frame);
        if self.frame > 0 && self.frame % 20 == 0 && !self.app.busy() {
            self.show_page(ctx);
        }
        // Without this an unfocused window would stop drawing.
        ctx.request_repaint();
        // Answers from the internet take longer than the frames do, but not forever.
        let waiting = (matches!(self.app.dialog, Some(app::Dialog::Lookup(_))) && self.app.net.is_some() || matches!(self.app.dialog, Some(app::Dialog::Check(_))) && self.app.busy()) && ctx.input(|i| i.time) < if self.app.busy() { 100.0 } else { 45.0 };
        if !(waiting && self.frame + 1 == FRAMES) {
            self.frame += 1;
        }
        if self.frame == FRAMES && self.picture.is_none() {
            let (tx, rx) = channel();
            self.picture = Some(rx);
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |image| {
                let _ = tx.send(image);
                ctx2.request_repaint();
            });
        }
        if let Some(image) = self.picture.as_ref().and_then(|r| r.try_recv().ok()) {
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
            let saved = image::save_buffer(&self.file, &bytes, image.resolution()[0] as u32, image.resolution()[1] as u32, image::ColorType::Rgba8);
            *self.result.lock().unwrap_or_else(|e| e.into_inner()) = saved.err().map(|e| e.to_string());
            self.app.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui, frame);
    }
}

/// A record with a label: the program's own icon.
fn icon() -> egui::IconData {
    const SIZE: usize = 64;
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
            let r = (dx * dx + dy * dy).sqrt();
            let ring = (r * 0.9).sin() * 8.0;
            let c: [u8; 4] = match r {
                r if r < 3.0 => [250, 250, 246, 255],
                r if r < 12.0 => [0x75, 0xa6, 0x55, 255],
                r if r < 30.5 => [(46.0 + ring) as u8, (50.0 + ring) as u8, (56.0 + ring) as u8, 255],
                _ => [0; 4],
            };
            rgba.extend(c);
        }
    }
    egui::IconData { rgba, width: SIZE as u32, height: SIZE as u32 }
}

/// Programs started by a click on macOS do not see the folders where Homebrew puts ffmpeg and lame.
#[cfg(target_os = "macos")]
fn find_helpers() {
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from) {
        if !folders.contains(&extra) {
            folders.push(extra);
        }
    }
    if let Ok(path) = std::env::join_paths(folders) {
        std::env::set_var("PATH", path);
    }
}

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    find_helpers();
    let mut args = std::env::args_os().skip(1);
    if std::env::args_os().nth(1).is_some_and(|a| a == "--mcp") {
        return match mcp::serve(&share::folder(), std::io::stdin().lock(), std::io::stdout().lock()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let mut shot = None;
    let mut page = String::new();
    let mut dark = false;
    let mut folder = None;
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            match args.next() {
                Some(f) => shot = Some(PathBuf::from(f)),
                None => {
                    eprintln!("--screenshot needs a file name");
                    return ExitCode::FAILURE;
                }
            }
        } else if a == "--dark" {
            dark = true;
        } else if a == "--page" {
            page = args.next().unwrap_or_default().to_string_lossy().into_owned();
        } else {
            folder = std::path::absolute(a).ok().filter(|p| p.is_dir());
        }
    }

    let mut view = egui::ViewportBuilder::default()
        .with_title("Consigliere")
        .with_app_id("consigliere")
        .with_inner_size([1374.0, 900.0])
        .with_min_inner_size([820.0, 520.0])
        .with_icon(icon());
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions::default();
    if shot.is_some() {
        view = view.with_active(false);
        if cfg!(windows) {
            view = view.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
        #[cfg(target_os = "macos")]
        {
            options.event_loop_builder = Some(Box::new(|b| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                b.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    options.viewport = view;

    let wanted = shot.is_some();
    let result = Arc::new(std::sync::Mutex::new(wanted.then(|| "no picture was taken".to_string())));
    let result2 = result.clone();
    let run = eframe::run_native(
        "Consigliere",
        options,
        Box::new(move |cc| {
            ui::colors::style(&cc.egui_ctx);
            if shot.is_none() {
                settings::take_over();
                undo::clean_up();
            }
            let mut app = app::App::new(&cc.egui_ctx, shot.is_none(), folder);
            if dark {
                app.s.look = settings::Look::Dark;
            }
            Ok(match shot {
                Some(file) => Box::new(Shot { app, file, page, frame: 0, picture: None, result: result2 }),
                None => Box::new(app),
            })
        }),
    );
    if let Err(e) = run {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    let failed = result.lock().unwrap_or_else(|e| e.into_inner()).take();
    match failed {
        Some(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}
