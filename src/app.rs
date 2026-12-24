use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arboard::Clipboard;
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{
    Align, Align2, Color32, ColorImage, Context, CornerRadius, CursorIcon, Event, FontId, Id,
    ImeEvent, Key, KeyboardShortcut, Layout, Margin, Mesh, Modifiers, Pos2, Rect, RichText,
    ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions, Vec2,
};

use crate::decode::{decode_file, rasterize_svg, unpremultiply, unpremultiply_one, DecodedImage};
use crate::fonts::{configure_japanese_fonts_from_preloaded, PreloadedFonts};
use crate::formats::{human_size, same_path, scan_sibling_images, IMAGE_EXTS};
use crate::gl_canvas::{
    make_paint_callback, screen_to_source_pixel, should_use_nearest, DrawParams, GlCanvas, TexSlot,
};
use crate::image_cache::{CacheEvent, ImageCache, DEFAULT_BUDGET_BYTES};
use crate::single_instance::{self, SingleInstanceServer};
use crate::storage::{AppLanguage, Interpolation, WheelMode, WorkspaceData};
use crate::ui_kit::*;
use crate::updater::{self, ReleaseInfo, UpdateCheckOutcome, CURRENT_VERSION};
use crate::{metadata, resample, trace};

/// Resources preloaded in background threads while the Win32 window / GL context are created.
pub struct StartupPreload {
    config: std::thread::JoinHandle<(WorkspaceData, PreloadedFonts)>,
    image: Option<std::thread::JoinHandle<Result<DecodedImage, String>>>,
}

impl StartupPreload {
    pub fn spawn(initial_file: Option<PathBuf>) -> Self {
        // The image decode gets its own thread so it overlaps with font / config I/O.
        let image = initial_file
            .filter(|p| p.is_file())
            .map(|p| std::thread::spawn(move || decode_file(&p)));
        let config = std::thread::spawn(|| (WorkspaceData::load(), PreloadedFonts::load()));
        Self { config, image }
    }
}

const ZOOM_MAX: f32 = 64.0;
const RAW_PREVIEW: &str = "RAW preview"; // `ImageMeta::decoder` of embedded RAW previews
const SVG_MAX_RASTER_SIDE: u32 = 8192;
const VIEW_SETTLE: Duration = Duration::from_millis(90);

struct StatusNotice {
    message: String,
    /// Shown only while the color picker has nothing to show.
    behind_picker: bool,
    created_at: Instant,
    duration: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FitKey {
    image_id: usize,
    frame: usize,
    w: u32,
    h: u32,
}

enum UiAsyncEvent {
    FilePicked(PathBuf),
    SiblingsScanned {
        for_path: PathBuf,
        files: Vec<PathBuf>,
    },
    ExternalOpen(Option<PathBuf>, Instant),
    Resampled {
        slot: TexSlot,
        key: FitKey,
        pixels: Vec<Color32>,
    },
    CompareRefLoaded {
        path: PathBuf,
        result: Result<DecodedImage, String>,
    },
    UpdateCheckFinished {
        result: Result<UpdateCheckOutcome, String>,
        manual: bool,
    },
    UpdateDownloadProgress {
        downloaded: u64,
        total: u64,
    },
    UpdateReadyToRestart(PathBuf),
    UpdateFailed(String),
}

struct ResampleJob {
    /// `MainFit` or `CompareFit`.
    slot: TexSlot,
    key: FitKey,
    image: Arc<DecodedImage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Memo,
    Details,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoScope {
    Current,
    FolderOthers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingNav {
    Step(isize),
    First,
    Last,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompareMode {
    Off,
    Split,
    SideBySide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SampledPixel {
    x: u32,
    y: u32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

/// Canvas view: zoom is "physical display pixels per image pixel".
struct ViewState {
    fit: bool,
    zoom: f32,
    target_zoom: f32,
    /// Cursor anchor (physical px from canvas center) for animated zoom.
    zoom_anchor: Vec2,
    /// Image center offset from canvas center, in physical pixels.
    pan: Vec2,
    /// Clockwise quarter turns (0..=3).
    rotation: u8,
    last_change: Instant,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            fit: true,
            zoom: 1.0,
            target_zoom: 1.0,
            zoom_anchor: Vec2::ZERO,
            pan: Vec2::ZERO,
            rotation: 0,
            last_change: Instant::now(),
        }
    }
}

struct AnimState {
    frame: usize,
    playing: bool,
    next_at: Instant,
}

pub struct RustViewerApp {
    ui_event_tx: Sender<UiAsyncEvent>,
    ui_event_rx: Receiver<UiAsyncEvent>,
    resample_tx: Sender<ResampleJob>,

    cache: ImageCache,
    single_instance_enabled: Arc<AtomicBool>,
    _single_instance_server: Option<SingleInstanceServer>,

    // Current image
    current_path: Option<PathBuf>,
    current: Option<Arc<DecodedImage>>,
    load_error: Option<String>,
    siblings: Vec<PathBuf>,
    sibling_index: Option<usize>,
    siblings_scanning: bool,
    pending_nav: Vec<PendingNav>,
    nav_forward: bool,

    // Bit-exact OpenGL canvas renderer (replaces egui SRGB8_ALPHA8 path for 0/256 color error)
    gl: Option<Arc<eframe::glow::Context>>,
    gl_canvas: Option<Arc<Mutex<GlCanvas>>>,
    gl_full_loaded: Option<(usize, usize)>,
    gl_fit_loaded: Option<FitKey>,
    gl_cmp_loaded: Option<usize>,
    gl_cmp_fit_loaded: Option<FitKey>,
    cmp_fit_inflight: Option<FitKey>,

    // Fallback GPU textures (only used if GL context is unavailable)
    tex_full: Option<TextureHandle>,
    /// Startup trace: an image texture has been drawn at least once.
    image_painted: bool,
    tex_full_frame: usize,
    tex_full_interp: Interpolation,
    tex_fit: Option<(TextureHandle, FitKey)>,
    fit_inflight: Option<FitKey>,
    checker_tex: Option<TextureHandle>,
    max_texture_side: usize,

    // Color picker & 2-image compare mode (zero UI overlaid on the image)
    color_picker: bool,
    hovered_pixel: Option<SampledPixel>,
    picker_copied: Option<(String, Instant)>,
    compare_mode: CompareMode,
    compare_ref_path: Option<PathBuf>,
    /// The reference was chosen by the user (Shift+V), not picked automatically.
    compare_pinned: bool,
    compare_ref: Option<Arc<DecodedImage>>,
    compare_split: f32,
    dragging_split: bool,

    view: ViewState,
    anim: AnimState,
    canvas_px: Vec2,
    wheel_accum: f32,

    clipboard: Option<Clipboard>,
    status_notice: Option<StatusNotice>,

    // Sidebar (default CLOSED)
    sidebar_open: bool,
    sidebar_tab: SidebarTab,
    memo_scope: MemoScope,
    /// Image whose memo the editor showed last (its undo history belongs to that memo).
    memo_shown_for: Option<PathBuf>,
    was_focused: bool,
    ime_composing: bool,
    last_ime_commit: Option<Instant>,
    ime_discard_stale_until: Option<Instant>,
    workspace: WorkspaceData,
    workspace_dirty: bool,
    last_save: Instant,
    show_shortcuts_modal: bool,
    window_title: String,

    // Pattern A self-updater
    update_checking: bool,
    available_update: Option<ReleaseInfo>,
    show_update_modal: bool,
    update_downloading: bool,
    update_progress: Option<(u64, u64)>,
    update_error: Option<String>,

    // Opt-in startup trace
    trace_first_paint_frame: Option<u64>,
    trace_done: bool,
    trace_warm_from: Option<Instant>,
}

impl RustViewerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_file: Option<PathBuf>,
        preload: StartupPreload,
    ) -> Self {
        trace::stage("window+gl ready");
        apply_neutral_dark_theme(&cc.egui_ctx);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);

        let (workspace, fonts) = preload
            .config
            .join()
            .unwrap_or_else(|_| (WorkspaceData::load(), PreloadedFonts::load()));
        configure_japanese_fonts_from_preloaded(&cc.egui_ctx, fonts);
        trace::stage("config+fonts joined");

        let (ui_event_tx, ui_event_rx) = unbounded();

        let single_instance_enabled = Arc::new(AtomicBool::new(workspace.single_instance));
        let ipc_tx = ui_event_tx.clone();
        let ipc_ctx = cc.egui_ctx.clone();
        let single_instance_server =
            single_instance::start_server(Arc::clone(&single_instance_enabled), move |p| {
                let _ = ipc_tx.send(UiAsyncEvent::ExternalOpen(p, Instant::now()));
                ipc_ctx.request_repaint();
            });

        let waker_ctx = cc.egui_ctx.clone();
        let cache = ImageCache::new(
            DEFAULT_BUDGET_BYTES,
            Arc::new(move || waker_ctx.request_repaint()),
        );

        // Dedicated latest-only resample / SVG re-raster worker.
        let (resample_tx, resample_rx) = unbounded::<ResampleJob>();
        {
            let tx = ui_event_tx.clone();
            let ctx = cc.egui_ctx.clone();
            let _ = std::thread::Builder::new()
                .name("rv-resample".into())
                .spawn(move || {
                    // Latest job per slot: [main image, compare reference].
                    let mut queue: [Option<ResampleJob>; 2] = [None, None];
                    let index = |job: &ResampleJob| (job.slot == TexSlot::CompareFit) as usize;
                    loop {
                        if queue.iter().all(Option::is_none) {
                            let Ok(job) = resample_rx.recv() else { break };
                            let i = index(&job);
                            queue[i] = Some(job);
                        }
                        while let Ok(newer) = resample_rx.try_recv() {
                            let i = index(&newer);
                            queue[i] = Some(newer);
                        }
                        let Some(job) = queue.iter_mut().find_map(Option::take) else {
                            continue;
                        };
                        let img = &job.image;
                        let pixels = if let Some(tree) = img.svg.as_ref() {
                            Some(rasterize_svg(tree, job.key.w, job.key.h))
                        } else {
                            img.frames.get(job.key.frame).and_then(|f| {
                                resample::lanczos3(
                                    &f.pixels,
                                    img.raster_w,
                                    img.raster_h,
                                    job.key.w,
                                    job.key.h,
                                )
                            })
                        };
                        if let Some(pixels) = pixels {
                            let _ = tx.send(UiAsyncEvent::Resampled {
                                slot: job.slot,
                                key: job.key,
                                pixels,
                            });
                            ctx.request_repaint();
                        }
                    }
                });
        }

        let gl = cc.gl.clone();
        let gl_canvas = gl.as_ref().and_then(|g| match GlCanvas::new(g) {
            Ok(mut c) => {
                if let Some(verify_path) = std::env::var_os("RUSTVIEWER_VERIFY_EXACT") {
                    let report = match c.verify_bit_exact_on_gpu(g) {
                        Ok((mismatches, max_diff)) => format!(
                            "EXACT_COLOR_CHECK pass={} mismatches={mismatches} max_diff={max_diff}\n",
                            mismatches == 0
                        ),
                        Err(e) => format!("EXACT_COLOR_CHECK pass=false err={e}\n"),
                    };
                    let _ = std::fs::write(&verify_path, report);
                    cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Some(Arc::new(Mutex::new(c)))
            }
            Err(_) => None,
        });

        let max_texture_side = cc
            .gl
            .as_ref()
            .map(|gl| unsafe {
                use eframe::glow::HasContext;
                gl.get_parameter_i32(eframe::glow::MAX_TEXTURE_SIZE) as usize
            })
            .filter(|&s| s >= 2048)
            .unwrap_or(8192);

        let mut app = Self {
            ui_event_tx,
            ui_event_rx,
            resample_tx,
            cache,
            single_instance_enabled,
            _single_instance_server: single_instance_server,
            current_path: None,
            current: None,
            load_error: None,
            siblings: Vec::new(),
            sibling_index: None,
            siblings_scanning: false,
            pending_nav: Vec::new(),
            nav_forward: true,
            gl,
            gl_canvas,
            gl_full_loaded: None,
            gl_fit_loaded: None,
            gl_cmp_loaded: None,
            gl_cmp_fit_loaded: None,
            cmp_fit_inflight: None,
            tex_full: None,
            image_painted: false,
            tex_full_frame: 0,
            tex_full_interp: Interpolation::Smooth,
            tex_fit: None,
            fit_inflight: None,
            checker_tex: None,
            max_texture_side,
            color_picker: false,
            hovered_pixel: None,
            picker_copied: None,
            compare_mode: CompareMode::Off,
            compare_ref_path: None,
            compare_pinned: false,
            compare_ref: None,
            compare_split: 0.5,
            dragging_split: false,
            view: ViewState::default(),
            anim: AnimState {
                frame: 0,
                playing: true,
                next_at: Instant::now(),
            },
            canvas_px: Vec2::new(1280.0, 740.0),
            wheel_accum: 0.0,
            clipboard: None,
            status_notice: None,
            sidebar_open: false,
            sidebar_tab: SidebarTab::Memo,
            memo_scope: MemoScope::Current,
            memo_shown_for: None,
            was_focused: true,
            ime_composing: false,
            last_ime_commit: None,
            ime_discard_stale_until: None,
            workspace,
            workspace_dirty: false,
            last_save: Instant::now(),
            show_shortcuts_modal: false,
            window_title: "RustViewer".into(),
            update_checking: false,
            available_update: None,
            show_update_modal: false,
            update_downloading: false,
            update_progress: None,
            update_error: None,
            trace_first_paint_frame: None,
            trace_done: trace::trace_target().is_none(),
            trace_warm_from: None,
        };

        if let Some(path) = initial_file {
            let preloaded = preload.image.and_then(|h| h.join().ok());
            trace::stage("initial decode joined");
            match preloaded {
                Some(Ok(img)) => {
                    app.cache.insert_ready(Arc::new(img));
                    app.open_image(path);
                }
                Some(Err(err)) => {
                    app.open_image(path);
                    app.load_error = Some(err);
                }
                None => app.open_image(path),
            }
        }

        updater::set_english(app.is_en());
        if let Some(kept) = app.workspace.recovered_from.take() {
            let kept = file_name(&kept);
            let msg = if app.is_en() {
                format!("Settings file was damaged: restored what was readable (original kept as {kept})")
            } else {
                format!("設定ファイルが壊れていたため、読める分を復元しました（元の内容は {kept} に保存）")
            };
            app.show_notice(msg);
            if let Some(n) = app.status_notice.as_mut() {
                n.duration = Duration::from_secs(8);
            }
        }

        if app.workspace.auto_check_updates {
            app.start_update_check(cc.egui_ctx.clone(), false, Duration::from_millis(1500));
        }
        app
    }

    #[inline]
    fn is_en(&self) -> bool {
        self.workspace.language == AppLanguage::En
    }

    #[inline]
    fn tr<'a>(&self, ja: &'a str, en: &'a str) -> &'a str {
        if self.is_en() {
            en
        } else {
            ja
        }
    }

    fn show_notice(&mut self, msg: impl Into<String>) {
        self.status_notice = Some(StatusNotice {
            message: msg.into(),
            behind_picker: false,
            created_at: Instant::now(),
            duration: Duration::from_millis(2200),
        });
    }

    fn clipboard(&mut self) -> Option<&mut Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    fn copy_text(&mut self, text: &str) -> bool {
        self.clipboard()
            .map(|cb| cb.set_text(text.to_owned()).is_ok())
            .unwrap_or(false)
    }

    // ------------------------------------------------------------------
    // Update checks (Pattern A)
    // ------------------------------------------------------------------

    fn start_update_check(&mut self, ctx: Context, manual: bool, delay: Duration) {
        if self.update_checking || self.update_downloading {
            return;
        }
        self.update_checking = true;
        if manual {
            let msg = self.tr("アップデートを確認中...", "Checking for updates...").to_string();
            self.show_notice(msg);
        }
        let tx = self.ui_event_tx.clone();
        std::thread::spawn(move || {
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            let result = updater::check_latest_release(CURRENT_VERSION);
            let _ = tx.send(UiAsyncEvent::UpdateCheckFinished { result, manual });
            ctx.request_repaint();
        });
    }

    fn start_update_download(&mut self, ctx: Context) {
        if self.update_downloading {
            return;
        }
        let Some(rel) = self.available_update.clone() else {
            return;
        };
        self.update_downloading = true;
        self.update_error = None;
        self.update_progress = Some((0, rel.exe_size.unwrap_or(0)));
        let tx = self.ui_event_tx.clone();
        std::thread::spawn(move || {
            let mut last_notify = Instant::now();
            let res = updater::download_and_apply_update(&rel, |downloaded, total| {
                if last_notify.elapsed() >= Duration::from_millis(60) || downloaded == total {
                    last_notify = Instant::now();
                    let _ = tx.send(UiAsyncEvent::UpdateDownloadProgress { downloaded, total });
                    ctx.request_repaint();
                }
            });
            match res {
                Ok(new_exe) => {
                    let _ = tx.send(UiAsyncEvent::UpdateReadyToRestart(new_exe));
                }
                Err(err) => {
                    let _ = tx.send(UiAsyncEvent::UpdateFailed(err));
                }
            }
            ctx.request_repaint();
        });
    }

    fn restart_into_updated_exe(&mut self, ctx: &Context, new_exe: PathBuf) {
        self.workspace.save_sync();
        self.workspace_dirty = false;
        // Release the Named Pipe BEFORE spawning so the new process binds it cleanly.
        self._single_instance_server = None;
        let mut cmd = std::process::Command::new(&new_exe);
        if let Some(p) = self.current_path.as_ref() {
            cmd.arg(p);
        }
        if let Err(err) = cmd.spawn() {
            self.update_error = Some(if self.is_en() {
                format!("Failed to relaunch updated app ({err}). Please restart manually.")
            } else {
                format!("更新済みアプリの自動再起動に失敗しました ({err})。手動で起動し直してください。")
            });
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    // ------------------------------------------------------------------
    // Opening & navigation
    // ------------------------------------------------------------------

    fn open_file_dialog_async(&self) {
        let tx = self.ui_event_tx.clone();
        let en = self.is_en();
        let start_dir = self
            .current_path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf());
        std::thread::spawn(move || {
            let mut dlg = rfd::FileDialog::new()
                .set_title(if en {
                    "Open Image — RustViewer"
                } else {
                    "画像を開く — RustViewer"
                })
                .add_filter(if en { "Images" } else { "画像ファイル" }, IMAGE_EXTS)
                .add_filter(if en { "All Files" } else { "すべてのファイル" }, &["*"]);
            if let Some(d) = start_dir {
                dlg = dlg.set_directory(d);
            }
            if let Some(path) = dlg.pick_file() {
                let _ = tx.send(UiAsyncEvent::FilePicked(path));
            }
        });
    }

    /// Open a file from outside (CLI, dialog, drop, pipe): rescans its folder.
    fn open_image(&mut self, path: PathBuf) {
        let path = if path.is_relative() {
            std::env::current_dir().map(|d| d.join(&path)).unwrap_or(path)
        } else {
            path
        };
        if path.is_dir() {
            let first = scan_sibling_images(&path.join("_"))
                .into_iter()
                .find(|p| p.is_file());
            match first {
                Some(f) => return self.open_image(f),
                None => {
                    let msg = self.tr("フォルダに画像がありません", "No images in folder").to_string();
                    self.show_notice(msg);
                    return;
                }
            }
        }
        self.siblings = vec![path.clone()];
        self.sibling_index = Some(0);
        self.siblings_scanning = true;
        self.pending_nav.clear();
        self.workspace.record_recent(&path);
        self.workspace_dirty = true;

        let tx = self.ui_event_tx.clone();
        let for_path = path.clone();
        std::thread::spawn(move || {
            let files = scan_sibling_images(&for_path);
            let _ = tx.send(UiAsyncEvent::SiblingsScanned { for_path, files });
        });
        self.nav_forward = true;
        self.show_path(path);
    }

    /// Wanted set for the cache: [current, ahead x2, behind x1] in browsing direction.
    fn prefetch_list(&self, path: &Path) -> Vec<PathBuf> {
        let mut wanted = vec![path.to_path_buf()];
        let n = self.siblings.len();
        if let Some(i) = self.sibling_index.filter(|_| n > 1) {
            let step = |d: isize| self.siblings[((i as isize + d).rem_euclid(n as isize)) as usize].clone();
            let (ahead, behind) = if self.nav_forward { (1, -1) } else { (-1, 1) };
            for d in [ahead, ahead * 2, behind] {
                let p = step(d);
                if !wanted.iter().any(|w| same_path(w, &p)) {
                    wanted.push(p);
                }
            }
        }
        wanted
    }

    fn show_path(&mut self, path: PathBuf) {
        self.current_path = Some(path.clone());
        self.load_error = None;
        self.view.rotation = 0;
        self.view.fit = true;
        self.view.pan = Vec2::ZERO;
        self.view.last_change = Instant::now();
        let wanted = self.prefetch_list(&path);
        self.cache.navigate(wanted);
        if let Some(img) = self.cache.get(&path) {
            self.set_current(img);
        }
    }

    fn clear_gl_slot(&mut self, slot: TexSlot) {
        if let (Some(gl), Some(canvas)) = (self.gl.as_ref(), self.gl_canvas.as_ref()) {
            if let Ok(mut c) = canvas.lock() {
                c.clear_slot(gl, slot);
            }
        }
        match slot {
            TexSlot::MainFull => self.gl_full_loaded = None,
            TexSlot::MainFit => self.gl_fit_loaded = None,
            TexSlot::CompareFull => self.gl_cmp_loaded = None,
            TexSlot::CompareFit => self.gl_cmp_fit_loaded = None,
        }
    }

    fn set_current(&mut self, img: Arc<DecodedImage>) {
        self.current = Some(img);
        self.load_error = None;
        self.clear_gl_slot(TexSlot::MainFull);
        self.clear_gl_slot(TexSlot::MainFit);
        self.tex_full = None; // old GPU texture released right away
        self.tex_fit = None;
        self.fit_inflight = None;
        self.image_painted = false;
        self.hovered_pixel = None;
        self.anim = AnimState {
            frame: 0,
            playing: true,
            next_at: Instant::now(),
        };
        self.view.fit = true;
        self.view.pan = Vec2::ZERO;
        self.view.rotation = 0;
        self.view.last_change = Instant::now();
    }

    /// Seamless background upgrade from a compact secondary prefetch preview to full native pixels
    /// without resetting pan, zoom, or rotation.
    fn upgrade_current_from_preview(&mut self, img: Arc<DecodedImage>) {
        self.current = Some(img);
        self.clear_gl_slot(TexSlot::MainFull);
        self.tex_full = None;
        self.fit_inflight = None;
    }

    fn open_sibling(&mut self, delta: isize) {
        let n = self.siblings.len();
        if n <= 1 {
            if self.siblings_scanning {
                self.pending_nav.push(PendingNav::Step(delta));
            }
            return;
        }
        let i = self.sibling_index.unwrap_or(0) as isize;
        let ni = (i + delta).rem_euclid(n as isize) as usize;
        self.sibling_index = Some(ni);
        self.nav_forward = delta >= 0;
        let p = self.siblings[ni].clone();
        self.show_path(p);
    }

    fn open_first_sibling(&mut self) {
        if self.siblings.len() <= 1 && self.siblings_scanning {
            self.pending_nav.push(PendingNav::First);
            return;
        }
        self.open_sibling_at(0);
    }

    fn open_last_sibling(&mut self) {
        if self.siblings.len() <= 1 && self.siblings_scanning {
            self.pending_nav.push(PendingNav::Last);
            return;
        }
        if !self.siblings.is_empty() {
            self.open_sibling_at(self.siblings.len() - 1);
        }
    }

    fn toggle_color_picker(&mut self) {
        self.color_picker = !self.color_picker;
        if !self.color_picker {
            self.hovered_pixel = None;
        }
        let msg = match (self.color_picker, self.is_en()) {
            (true, true) => "Color picker ON (click pixel to copy #HEX, Shift+click for RGB)",
            (true, false) => "カラーピッカー ON（クリックで #HEX コピー / Shift+クリックで RGB）",
            (false, true) => "Color picker OFF",
            (false, false) => "カラーピッカー OFF",
        };
        self.show_notice(msg);
        if let Some(n) = self.status_notice.as_mut() {
            n.behind_picker = true;
        }
    }

    fn set_compare_ref(&mut self, img: Option<Arc<DecodedImage>>) {
        self.compare_ref = img;
        self.cmp_fit_inflight = None;
        self.clear_gl_slot(TexSlot::CompareFull);
        self.clear_gl_slot(TexSlot::CompareFit);
    }

    fn load_compare_ref_path(&mut self, ctx: &Context, path: PathBuf) {
        self.compare_ref_path = Some(path.clone());
        let cached = self
            .current
            .clone()
            .filter(|c| same_path(&c.path, &path))
            .or_else(|| self.cache.get(&path));
        let complete = cached.as_ref().is_some_and(|c| !c.is_preview);
        self.set_compare_ref(cached);
        if complete {
            return;
        }
        // Nothing yet, or only a reduced prefetch preview (shown meanwhile): decode it in full.
        let tx = self.ui_event_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = decode_file(&path);
            let _ = tx.send(UiAsyncEvent::CompareRefLoaded { path, result });
            ctx.request_repaint();
        });
    }

    fn pin_compare_reference(&mut self, ctx: &Context) {
        if !self.current_is_on_screen() {
            return;
        }
        let Some(path) = self.current_path.clone() else {
            return;
        };
        let name = file_name(&path);
        self.compare_pinned = true;
        if self.compare_mode == CompareMode::Off {
            // Decoded only once compare mode is on, so a pin costs no memory.
            self.compare_ref_path = Some(path);
        } else {
            self.load_compare_ref_path(ctx, path);
        }
        let msg = if self.is_en() {
            format!("Pinned compare reference: {name} (press V to compare)")
        } else {
            format!("比較元に固定: {name}（V キーで比較表示）")
        };
        self.show_notice(msg);
    }

    /// Leave compare mode and free the reference image. A pinned reference stays selected.
    fn exit_compare_mode(&mut self) {
        self.compare_mode = CompareMode::Off;
        self.dragging_split = false;
        self.set_compare_ref(None);
        if !self.compare_pinned {
            self.compare_ref_path = None;
        }
    }

    /// The image being shown is the selected one, i.e. nothing newer is still loading.
    /// Actions on "this image" must not hit a file that is not visible yet.
    fn current_is_on_screen(&mut self) -> bool {
        let shown = match (self.current_path.as_deref(), self.current.as_ref()) {
            (Some(p), Some(c)) => same_path(p, &c.path),
            // A file that cannot be opened is named in the error card: that counts as visible.
            (Some(_), None) => self.load_error.is_some(),
            (None, _) => false,
        };
        if !shown && self.current_path.is_some() {
            let msg = self
                .tr(
                    "まだ読み込み中のため、何もしませんでした",
                    "Still loading, so nothing was done",
                )
                .to_string();
            self.show_notice(msg);
        }
        shown
    }

    fn cycle_compare_mode(&mut self, ctx: &Context) {
        if self.current.is_none() {
            return;
        }
        let next = match self.compare_mode {
            CompareMode::Off => CompareMode::Split,
            CompareMode::Split => CompareMode::SideBySide,
            CompareMode::SideBySide => CompareMode::Off,
        };
        if next == CompareMode::Off {
            self.exit_compare_mode();
            let msg = self.tr("比較モード OFF", "Compare mode OFF").to_string();
            self.show_notice(msg);
            return;
        }
        // Ensure we have a reference image distinct from the current one if possible.
        let same_as_current = self
            .compare_ref_path
            .as_deref()
            .zip(self.current_path.as_deref())
            .is_some_and(|(a, b)| same_path(a, b));
        if self.compare_ref_path.is_none() || same_as_current {
            let n = self.siblings.len();
            let Some(i) = self.sibling_index.filter(|_| n > 1) else {
                let msg = self
                    .tr(
                        "比較対象がありません（Shift+V で比較元を固定してから別画像を開いてください）",
                        "No second image to compare (press Shift+V to pin a reference, then open another)",
                    )
                    .to_string();
                self.show_notice(msg);
                return;
            };
            let ref_path = self.siblings[if i > 0 { i - 1 } else { 1 }].clone();
            self.compare_pinned = false;
            self.load_compare_ref_path(ctx, ref_path);
        } else if self.compare_ref.is_none() {
            if let Some(p) = self.compare_ref_path.clone() {
                self.load_compare_ref_path(ctx, p);
            }
        }
        self.compare_mode = next;
        let msg = match (next, self.is_en()) {
            (CompareMode::Split, true) => "Compare: Split wipe (drag divider · V for side-by-side)",
            (CompareMode::Split, false) => "比較モード: スプリット（境界をドラッグ · V で並列表示）",
            (CompareMode::SideBySide, true) => "Compare: Side by side (V to exit)",
            (CompareMode::SideBySide, false) => "比較モード: 並べて比較（V で終了）",
            (CompareMode::Off, _) => "",
        };
        self.show_notice(msg);
    }

    fn open_sibling_at(&mut self, idx: usize) {
        if idx < self.siblings.len() && Some(idx) != self.sibling_index {
            self.nav_forward = self.sibling_index.map(|i| idx > i).unwrap_or(true);
            self.sibling_index = Some(idx);
            let p = self.siblings[idx].clone();
            self.show_path(p);
        }
    }

    fn delete_current(&mut self) {
        if !self.current_is_on_screen() {
            return;
        }
        let Some(path) = self.current_path.clone() else {
            return;
        };
        match crate::fileops::move_to_recycle_bin(&path) {
            Ok(()) => {
                let name = file_name(&path);
                self.cache.invalidate(&path);
                let idx = self.sibling_index.unwrap_or(0);
                self.siblings.retain(|p| !same_path(p, &path));
                if self.siblings.is_empty() {
                    self.exit_compare_mode();
                    self.clear_gl_slot(TexSlot::MainFull);
                    self.clear_gl_slot(TexSlot::MainFit);
                    self.current_path = None;
                    self.current = None;
                    self.load_error = None;
                    self.tex_full = None;
                    self.tex_fit = None;
                    self.sibling_index = None;
                } else {
                    let ni = idx.min(self.siblings.len() - 1);
                    self.sibling_index = Some(ni);
                    let p = self.siblings[ni].clone();
                    self.show_path(p);
                }
                let msg = if self.is_en() {
                    format!("Moved to Recycle Bin: {name}")
                } else {
                    format!("ゴミ箱へ移動: {name}")
                };
                self.show_notice(msg);
            }
            Err(e) if e == "cancelled" => {}
            Err(e) => {
                let msg = if self.is_en() {
                    format!("Delete failed: {e}")
                } else {
                    format!("削除に失敗: {e}")
                };
                self.show_notice(msg);
            }
        }
    }

    fn copy_image_to_clipboard(&mut self) {
        if !self.current_is_on_screen() {
            return;
        }
        let Some(img) = self.current.clone() else {
            return;
        };
        if img.is_preview {
            // The full-size pixels arrive within a moment; never copy the reduced preview.
            let msg = self
                .tr("原寸を読み込み中です。もう一度お試しください", "Loading full size. Please try again")
                .to_string();
            self.show_notice(msg);
            return;
        }
        let frame = self.anim.frame.min(img.frames.len().saturating_sub(1));
        let Some(f) = img.frames.get(frame) else {
            return;
        };
        let rgba = unpremultiply(&f.pixels);
        // Copy exactly what is displayed (including the view rotation).
        let orientation = match self.view.rotation % 4 {
            1 => 6,
            2 => 3,
            3 => 8,
            _ => 1,
        };
        let (w, h, bytes) = if orientation == 1 {
            (img.raster_w as usize, img.raster_h as usize, rgba)
        } else {
            let px: Vec<[u8; 4]> = rgba.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
            let (out, w, h) = metadata::apply_orientation(
                &px,
                img.raster_w as usize,
                img.raster_h as usize,
                orientation,
            );
            (w, h, out.into_iter().flatten().collect())
        };
        let ok = self
            .clipboard()
            .map(|cb| {
                cb.set_image(arboard::ImageData {
                    width: w,
                    height: h,
                    bytes: bytes.into(),
                })
                .is_ok()
            })
            .unwrap_or(false);
        let msg = match (ok, self.is_en()) {
            (true, true) => format!("Image copied ({w}×{h})"),
            (true, false) => format!("画像をコピーしました ({w}×{h})"),
            (false, true) => "Copy failed".to_string(),
            (false, false) => "コピーに失敗しました".to_string(),
        };
        self.show_notice(msg);
    }

    fn copy_path_to_clipboard(&mut self) {
        if let Some(p) = self.current_path.clone() {
            if self.copy_text(&p.to_string_lossy()) {
                let msg = self.tr("パスをコピーしました", "Path copied").to_string();
                self.show_notice(msg);
            }
        }
    }

    fn reveal_in_explorer(&self) {
        if let Some(p) = self.current_path.as_ref() {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", p.display()))
                .spawn();
        }
    }

    fn toggle_interpolation(&mut self) {
        self.workspace.interpolation = match self.workspace.interpolation {
            Interpolation::Smooth => Interpolation::Nearest,
            Interpolation::Nearest => Interpolation::Smooth,
        };
        self.workspace_dirty = true;
        let msg = match (self.workspace.interpolation, self.is_en()) {
            (Interpolation::Smooth, true) => "Upscale: Smooth",
            (Interpolation::Smooth, false) => "拡大補間: スムーズ",
            (Interpolation::Nearest, true) => "Upscale: Nearest (pixel-exact)",
            (Interpolation::Nearest, false) => "拡大補間: ニアレスト（ドットバイドット）",
        };
        self.show_notice(msg);
    }

    fn rotate(&mut self, clockwise: bool) {
        self.view.rotation = if clockwise {
            (self.view.rotation + 1) % 4
        } else {
            (self.view.rotation + 3) % 4
        };
        self.view.fit = true;
        self.view.pan = Vec2::ZERO;
        self.view.last_change = Instant::now();
    }

    // ------------------------------------------------------------------
    // Background events
    // ------------------------------------------------------------------

    fn poll_background_events(&mut self, ctx: &Context) {
        for ev in self.cache.poll() {
            match ev {
                CacheEvent::Ready(p, img) => {
                    if self.current_path.as_deref().is_some_and(|c| same_path(c, &p))
                        && !self
                            .current
                            .as_ref()
                            .is_some_and(|c| Arc::ptr_eq(c, &img))
                    {
                        let upgrading_preview = self.current.as_ref().is_some_and(|c| {
                            same_path(&c.path, &p) && c.is_preview && !img.is_preview
                        });
                        if upgrading_preview {
                            self.upgrade_current_from_preview(img);
                        } else {
                            self.set_current(img);
                        }
                    }
                }
                CacheEvent::Failed(p, err) => {
                    if self.current_path.as_deref().is_some_and(|c| same_path(c, &p)) {
                        self.current = None;
                        self.clear_gl_slot(TexSlot::MainFull);
                        self.clear_gl_slot(TexSlot::MainFit);
                        self.tex_full = None;
                        self.tex_fit = None;
                        self.load_error = Some(err);
                    }
                }
            }
        }

        while let Ok(ev) = self.ui_event_rx.try_recv() {
            match ev {
                UiAsyncEvent::FilePicked(path) => self.open_image(path),
                UiAsyncEvent::SiblingsScanned { for_path, files } => {
                    let still_current = self
                        .current_path
                        .as_deref()
                        .is_some_and(|c| same_path(c, &for_path));
                    if still_current {
                        self.siblings_scanning = false;
                        let start_idx = files.iter().position(|p| same_path(p, &for_path));
                        self.sibling_index = start_idx;
                        self.siblings = files;
                        let queued = std::mem::take(&mut self.pending_nav);
                        if let Some((target_idx, forward)) =
                            start_idx.and_then(|s| resolve_pending_nav(s, self.siblings.len(), &queued))
                        {
                            self.nav_forward = forward;
                            self.sibling_index = Some(target_idx);
                            let target_path = self.siblings[target_idx].clone();
                            self.show_path(target_path);
                        } else {
                            // Re-prime prefetch now that neighbours are known.
                            let wanted = self.prefetch_list(&for_path);
                            self.cache.navigate(wanted);
                        }
                    }
                }
                UiAsyncEvent::ExternalOpen(path_opt, received) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    if let Some(path) = path_opt {
                        self.open_image(path);
                        if trace::trace_target().is_some() {
                            // Warm-start trace: pipe receipt -> new image on screen.
                            self.trace_warm_from = Some(received);
                            self.trace_done = false;
                            self.trace_first_paint_frame = None;
                            self.image_painted = false;
                        }
                    }
                }
                UiAsyncEvent::Resampled { slot, key, pixels } => {
                    let compare = slot == TexSlot::CompareFit;
                    let (inflight, image) = if compare {
                        (&mut self.cmp_fit_inflight, &self.compare_ref)
                    } else {
                        (&mut self.fit_inflight, &self.current)
                    };
                    if inflight.as_ref() == Some(&key) {
                        *inflight = None;
                    }
                    let valid = image
                        .as_ref()
                        .is_some_and(|c| Arc::as_ptr(c) as usize == key.image_id);
                    if valid && pixels.len() == (key.w * key.h) as usize {
                        if let (Some(gl), Some(canvas)) = (self.gl.as_ref(), self.gl_canvas.as_ref()) {
                            if let Ok(mut c) = canvas.lock() {
                                c.upload(gl, slot, key.w, key.h, &pixels);
                                if compare {
                                    self.gl_cmp_fit_loaded = Some(key);
                                } else {
                                    self.gl_fit_loaded = Some(key);
                                }
                            }
                        } else if !compare {
                            let image = ColorImage {
                                size: [key.w as usize, key.h as usize],
                                pixels,
                            };
                            let tex = ctx.load_texture("rv-fit", image, TextureOptions::LINEAR);
                            self.tex_fit = Some((tex, key));
                        }
                    }
                }
                UiAsyncEvent::CompareRefLoaded { path, result } => {
                    if self.compare_ref_path.as_deref().is_some_and(|p| same_path(p, &path)) {
                        match result {
                            Ok(img) => {
                                if self.compare_mode != CompareMode::Off {
                                    self.set_compare_ref(Some(Arc::new(img)));
                                }
                            }
                            Err(err) => {
                                self.compare_pinned = false;
                                self.exit_compare_mode();
                                let msg = if self.is_en() {
                                    format!("Compare image failed: {err}")
                                } else {
                                    format!("比較画像の読み込みに失敗: {err}")
                                };
                                self.show_notice(msg);
                            }
                        }
                    }
                }
                UiAsyncEvent::UpdateCheckFinished { result, manual } => {
                    self.update_checking = false;
                    match result {
                        Ok(UpdateCheckOutcome::UpdateAvailable(info)) => {
                            let tag = info.tag_name.clone();
                            self.available_update = Some(info);
                            self.update_error = None;
                            if manual {
                                self.show_update_modal = true;
                            } else {
                                let msg = if self.is_en() {
                                    format!("Update {tag} available")
                                } else {
                                    format!("新バージョン {tag} が利用可能です")
                                };
                                self.show_notice(msg);
                            }
                        }
                        Ok(UpdateCheckOutcome::UpToDate { .. }) => {
                            self.available_update = None;
                            if manual {
                                let msg = if self.is_en() {
                                    format!("Up to date (v{CURRENT_VERSION})")
                                } else {
                                    format!("最新バージョンです (v{CURRENT_VERSION})")
                                };
                                self.show_notice(msg);
                            }
                        }
                        Err(err) => {
                            if manual {
                                let msg = if self.is_en() {
                                    format!("Update check failed: {err}")
                                } else {
                                    format!("更新確認エラー: {err}")
                                };
                                self.show_notice(msg);
                            }
                        }
                    }
                }
                UiAsyncEvent::UpdateDownloadProgress { downloaded, total } => {
                    self.update_progress = Some((downloaded, total));
                }
                UiAsyncEvent::UpdateReadyToRestart(new_exe) => {
                    self.update_downloading = false;
                    self.restart_into_updated_exe(ctx, new_exe);
                }
                UiAsyncEvent::UpdateFailed(err) => {
                    self.update_downloading = false;
                    self.update_error = Some(err);
                }
            }
        }

        if self.workspace_dirty && self.last_save.elapsed() > Duration::from_secs(1) {
            self.workspace.save_async();
            self.workspace_dirty = false;
            self.last_save = Instant::now();
        }

        // Window title follows the current file.
        let title = match self.current_path.as_ref() {
            Some(p) => format!("{} — RustViewer", file_name(p)),
            None => "RustViewer".to_string(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    fn handle_drag_and_drop(&mut self, ctx: &Context) {
        let dropped: Option<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = dropped {
            self.open_image(path);
        }
    }

    // ------------------------------------------------------------------
    // Windows IME reconciliation (same proven approach as RustPlayer)
    // ------------------------------------------------------------------

    fn finalize_active_ime(&mut self, ctx: &Context) {
        if !self.ime_composing {
            return;
        }
        complete_windows_ime_composition();
        self.ime_composing = false;
        self.last_ime_commit = Some(Instant::now());
        self.ime_discard_stale_until = Some(Instant::now());
        ctx.input_mut(|i| {
            i.events.retain(|ev| !matches!(ev, Event::Ime(_)));
            i.events.push(Event::Ime(ImeEvent::Disabled));
        });
    }

    /// Drop stale Preedit/Commit after a forced `ImmNotifyIME(CPS_COMPLETE)` and finalize the
    /// composition when the user clicks elsewhere, so text never jumps to the new caret.
    fn reconcile_ime_before_input(&mut self, ctx: &Context) {
        if let Some(started) = self.ime_discard_stale_until {
            if started.elapsed() > Duration::from_millis(400) {
                self.ime_discard_stale_until = None;
            } else {
                let mut discarding = true;
                ctx.input_mut(|i| filter_stale_ime_events(&mut i.events, &mut discarding));
                if !discarding {
                    self.ime_discard_stale_until = None;
                }
            }
        }
        if self.ime_composing {
            let should_finalize = ctx.input(|i| {
                i.pointer.any_pressed()
                    || (i.modifiers.command && i.key_pressed(Key::A))
                    || i.key_pressed(Key::Home)
                    || i.key_pressed(Key::End)
                    || i.key_pressed(Key::PageUp)
                    || i.key_pressed(Key::PageDown)
            });
            if should_finalize {
                self.finalize_active_ime(ctx);
            }
        }
    }

    // ------------------------------------------------------------------
    // Keyboard
    // ------------------------------------------------------------------

    fn handle_keyboard_shortcuts(&mut self, ctx: &Context) {
        let typing = ctx.wants_keyboard_input();
        let (ctrl_p, ctrl_o, ctrl_c, ctrl_shift_c, esc) = ctx.input(|i| {
            (
                i.modifiers.ctrl && i.key_pressed(Key::P),
                i.modifiers.ctrl && i.key_pressed(Key::O),
                i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(Key::C),
                i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::C),
                i.key_pressed(Key::Escape),
            )
        });
        // egui turns Ctrl+C into Event::Copy; detect that too when not typing.
        let copy_event = !typing && ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Copy)));

        if esc && self.show_update_modal && !self.update_downloading {
            self.show_update_modal = false;
            return;
        }
        if esc && self.show_shortcuts_modal {
            self.show_shortcuts_modal = false;
            return;
        }
        // A dialog covers the image: keys must not act on what is behind it (e.g. Delete).
        if self.show_update_modal || self.show_shortcuts_modal {
            if self.show_shortcuts_modal && ctx.input(|i| i.key_pressed(Key::Questionmark) || i.key_pressed(Key::F1)) {
                self.show_shortcuts_modal = false;
            }
            return;
        }
        if ctrl_p {
            self.sidebar_open = !self.sidebar_open;
            return;
        }
        if ctrl_o {
            self.open_file_dialog_async();
            return;
        }
        if typing {
            return;
        }
        if ctrl_shift_c {
            self.copy_path_to_clipboard();
            return;
        }
        if ctrl_c || copy_event {
            self.copy_image_to_clipboard();
            return;
        }

        enum Act {
            None,
            Prev,
            Next,
            First,
            Last,
            Fit,
            Actual,
            ZoomIn,
            ZoomOut,
            RotL,
            RotR,
            Interp,
            Checker,
            Picker,
            Compare,
            PinCompare,
            Sidebar,
            Delete,
            PlayPause,
            StepFwd,
            StepBack,
            Help,
            Esc,
        }
        let act = ctx.input(|i| {
            let k = |key| i.key_pressed(key);
            if k(Key::ArrowLeft) || k(Key::PageUp) || k(Key::Backspace) {
                Act::Prev
            } else if k(Key::ArrowRight) || k(Key::PageDown) {
                Act::Next
            } else if k(Key::Home) {
                Act::First
            } else if k(Key::End) {
                Act::Last
            } else if k(Key::F) || k(Key::Num0) {
                Act::Fit
            } else if k(Key::Num1) {
                Act::Actual
            } else if k(Key::Plus) || k(Key::Equals) || k(Key::ArrowUp) {
                Act::ZoomIn
            } else if k(Key::Minus) || k(Key::ArrowDown) {
                Act::ZoomOut
            } else if k(Key::R) && i.modifiers.shift {
                Act::RotL
            } else if k(Key::R) {
                Act::RotR
            } else if k(Key::L) {
                Act::RotL
            } else if k(Key::N) {
                Act::Interp
            } else if k(Key::T) {
                Act::Checker
            } else if k(Key::I) {
                Act::Picker
            } else if k(Key::V) && i.modifiers.shift {
                Act::PinCompare
            } else if k(Key::V) {
                Act::Compare
            } else if k(Key::Tab) {
                Act::Sidebar
            } else if k(Key::Delete) {
                Act::Delete
            } else if k(Key::Space) || k(Key::K) {
                Act::PlayPause
            } else if k(Key::Period) {
                Act::StepFwd
            } else if k(Key::Comma) {
                Act::StepBack
            } else if k(Key::Questionmark) || k(Key::F1) {
                Act::Help
            } else if k(Key::Escape) {
                Act::Esc
            } else {
                Act::None
            }
        });
        match act {
            Act::None => {}
            Act::Prev => self.open_sibling(-1),
            Act::Next => self.open_sibling(1),
            Act::First => self.open_first_sibling(),
            Act::Last => self.open_last_sibling(),
            Act::Fit => self.set_fit(),
            Act::Actual => self.set_zoom_at(1.0, Vec2::ZERO, false),
            Act::ZoomIn => self.zoom_step(1.25, Vec2::ZERO),
            Act::ZoomOut => self.zoom_step(1.0 / 1.25, Vec2::ZERO),
            Act::RotL => self.rotate(false),
            Act::RotR => self.rotate(true),
            Act::Interp => self.toggle_interpolation(),
            Act::Checker => {
                self.workspace.checkerboard = !self.workspace.checkerboard;
                self.workspace_dirty = true;
            }
            Act::Picker => self.toggle_color_picker(),
            Act::Compare => self.cycle_compare_mode(ctx),
            Act::PinCompare => self.pin_compare_reference(ctx),
            Act::Sidebar => self.sidebar_open = !self.sidebar_open,
            Act::Delete => self.delete_current(),
            Act::PlayPause => self.toggle_anim(),
            Act::StepFwd => self.step_anim(true),
            Act::StepBack => self.step_anim(false),
            Act::Help => self.show_shortcuts_modal = true,
            Act::Esc => {
                if self.color_picker {
                    self.color_picker = false;
                    self.hovered_pixel = None;
                } else if self.compare_mode != CompareMode::Off {
                    self.exit_compare_mode();
                } else if self.sidebar_open {
                    self.sidebar_open = false;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Animation
    // ------------------------------------------------------------------

    fn is_animated(&self) -> bool {
        self.current.as_ref().is_some_and(|c| c.is_animated())
    }

    fn toggle_anim(&mut self) {
        if self.is_animated() {
            self.anim.playing = !self.anim.playing;
            self.anim.next_at = Instant::now();
        }
    }

    fn step_anim(&mut self, forward: bool) {
        let Some(n) = self.current.as_ref().map(|c| c.frames.len()).filter(|&n| n > 1) else {
            return;
        };
        self.anim.playing = false;
        self.anim.frame = if forward {
            (self.anim.frame + 1) % n
        } else {
            (self.anim.frame + n - 1) % n
        };
    }

    fn tick_animation(&mut self, ctx: &Context) {
        let Some(img) = self.current.clone() else {
            return;
        };
        if !img.is_animated() || !self.anim.playing {
            return;
        }
        let now = Instant::now();
        if now >= self.anim.next_at {
            // Catch up without spinning if the window was hidden for a while.
            let mut guard = 0;
            while now >= self.anim.next_at && guard < img.frames.len() {
                self.anim.frame = (self.anim.frame + 1) % img.frames.len();
                let d = img.frames[self.anim.frame].delay_ms.max(10);
                self.anim.next_at += Duration::from_millis(d as u64);
                guard += 1;
            }
            if now >= self.anim.next_at {
                self.anim.next_at = now + Duration::from_millis(img.frames[self.anim.frame].delay_ms as u64);
            }
        }
        ctx.request_repaint_after(self.anim.next_at.saturating_duration_since(now));
    }

    // ------------------------------------------------------------------
    // View math (all in physical pixels)
    // ------------------------------------------------------------------

    /// Displayed (rotation-aware) logical image size.
    fn display_dims(&self) -> Option<(f32, f32)> {
        let img = self.current.as_ref()?;
        let (w, h) = (img.width as f32, img.height as f32);
        Some(if self.view.rotation % 2 == 1 { (h, w) } else { (w, h) })
    }

    fn fit_zoom(&self) -> f32 {
        let Some((w, h)) = self.display_dims() else {
            return 1.0;
        };
        let z = (self.canvas_px.x / w).min(self.canvas_px.y / h);
        let is_svg = self.current.as_ref().is_some_and(|c| c.svg.is_some());
        // Rasters: shrink-only (never blur small images). SVG: fill the window crisply.
        if is_svg {
            z.max(0.0001)
        } else {
            z.min(1.0).max(0.0001)
        }
    }

    fn min_zoom(&self) -> f32 {
        (self.fit_zoom() * 0.25).min(0.05)
    }

    fn set_fit(&mut self) {
        self.view.fit = true;
        self.view.pan = Vec2::ZERO;
        self.view.last_change = Instant::now();
    }

    /// Jump to zoom `z` keeping the image point under `anchor` fixed.
    fn set_zoom_at(&mut self, z: f32, anchor: Vec2, animate: bool) {
        let z = z.clamp(self.min_zoom(), ZOOM_MAX);
        if self.view.fit {
            self.view.zoom = self.fit_zoom();
            self.view.fit = false;
        }
        self.view.target_zoom = z;
        self.view.zoom_anchor = anchor;
        if !animate {
            self.apply_zoom(z);
        }
        self.view.last_change = Instant::now();
    }

    fn zoom_step(&mut self, factor: f32, anchor: Vec2) {
        let base = if self.view.fit {
            self.fit_zoom()
        } else {
            self.view.target_zoom
        };
        // Snap through 100% so users can always land on pixel-exact.
        let mut z = base * factor;
        if (base < 1.0 && z > 1.0) || (base > 1.0 && z < 1.0) {
            z = 1.0;
        }
        self.set_zoom_at(z, anchor, true);
    }

    fn apply_zoom(&mut self, new_z: f32) {
        let old = self.view.zoom.max(1e-6);
        let m = self.view.zoom_anchor;
        self.view.pan = m - (m - self.view.pan) * (new_z / old);
        self.view.zoom = new_z;
    }

    fn animate_zoom(&mut self, ctx: &Context) {
        if self.view.fit {
            return;
        }
        let target = self.view.target_zoom;
        let cur = self.view.zoom;
        if (target / cur).ln().abs() < 0.002 {
            if cur != target {
                self.apply_zoom(target);
            }
            return;
        }
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
        let k = (dt * 22.0).min(1.0);
        let next = (cur.ln() + (target.ln() - cur.ln()) * k).exp();
        self.apply_zoom(next);
        self.view.last_change = Instant::now();
        ctx.request_repaint();
    }

    fn clamp_pan(&mut self, dw: f32, dh: f32) {
        let cw = self.canvas_px.x;
        let ch = self.canvas_px.y;
        let lim_x = ((dw - cw) * 0.5).max(0.0);
        let lim_y = ((dh - ch) * 0.5).max(0.0);
        self.view.pan.x = self.view.pan.x.clamp(-lim_x, lim_x);
        self.view.pan.y = self.view.pan.y.clamp(-lim_y, lim_y);
    }

    fn effective_zoom(&self) -> f32 {
        if self.view.fit {
            self.fit_zoom()
        } else {
            self.view.zoom
        }
    }

    // ------------------------------------------------------------------
    // Textures
    // ------------------------------------------------------------------

    fn ensure_full_texture(&mut self, ctx: &Context) {
        let Some(img) = self.current.clone() else {
            return;
        };
        let frame = self.anim.frame.min(img.frames.len().saturating_sub(1));
        let img_id = Arc::as_ptr(&img) as usize;
        if let (Some(gl), Some(canvas)) = (self.gl.as_ref(), self.gl_canvas.as_ref()) {
            if self.gl_full_loaded == Some((img_id, frame)) {
                return;
            }
            let f = &img.frames[frame];
            let max = self.max_texture_side as u32;
            if img.raster_w > max || img.raster_h > max {
                let (tw, th) = resample::fit_within(img.raster_w, img.raster_h, max, max);
                let px = resample::lanczos3(&f.pixels, img.raster_w, img.raster_h, tw, th)
                    .unwrap_or_else(|| vec![Color32::TRANSPARENT; (tw * th) as usize]);
                if let Ok(mut c) = canvas.lock() {
                    c.upload(gl, TexSlot::MainFull, tw, th, &px);
                }
            } else if let Ok(mut c) = canvas.lock() {
                // Zero-copy direct upload from decoded slice (avoids 33 MB temporary clone on 4K).
                c.upload(gl, TexSlot::MainFull, img.raster_w, img.raster_h, &f.pixels);
            }
            self.gl_full_loaded = Some((img_id, frame));
            return;
        }

        let interp = self.workspace.interpolation;
        let options = TextureOptions {
            magnification: match interp {
                Interpolation::Smooth => egui::TextureFilter::Linear,
                Interpolation::Nearest => egui::TextureFilter::Nearest,
            },
            minification: egui::TextureFilter::Linear,
            wrap_mode: egui::TextureWrapMode::ClampToEdge,
            mipmap_mode: None,
        };
        let need = self.tex_full.is_none() || self.tex_full_frame != frame || self.tex_full_interp != interp;
        if !need {
            return;
        }
        let f = &img.frames[frame];
        let max = self.max_texture_side as u32;
        let image = if img.raster_w > max || img.raster_h > max {
            let (tw, th) = resample::fit_within(img.raster_w, img.raster_h, max, max);
            let px = resample::lanczos3(&f.pixels, img.raster_w, img.raster_h, tw, th)
                .unwrap_or_else(|| vec![Color32::TRANSPARENT; (tw * th) as usize]);
            ColorImage {
                size: [tw as usize, th as usize],
                pixels: px,
            }
        } else {
            ColorImage {
                size: [img.raster_w as usize, img.raster_h as usize],
                pixels: f.pixels.clone(),
            }
        };
        match self.tex_full.as_mut() {
            Some(tex) if tex.size() == image.size => tex.set(image, options),
            _ => self.tex_full = Some(ctx.load_texture("rv-full", image, options)),
        }
        self.tex_full_frame = frame;
        self.tex_full_interp = interp;
    }

    fn ensure_compare_texture(&mut self) {
        let Some(ref_img) = self.compare_ref.clone() else {
            return;
        };
        let ref_id = Arc::as_ptr(&ref_img) as usize;
        if self.gl_cmp_loaded == Some(ref_id) {
            return;
        }
        let Some(f) = ref_img.frames.first() else {
            return;
        };
        if let (Some(gl), Some(canvas)) = (self.gl.as_ref(), self.gl_canvas.as_ref()) {
            let max = self.max_texture_side as u32;
            if ref_img.raster_w > max || ref_img.raster_h > max {
                let (tw, th) = resample::fit_within(ref_img.raster_w, ref_img.raster_h, max, max);
                let px = resample::lanczos3(&f.pixels, ref_img.raster_w, ref_img.raster_h, tw, th)
                    .unwrap_or_else(|| vec![Color32::TRANSPARENT; (tw * th) as usize]);
                if let Ok(mut c) = canvas.lock() {
                    c.upload(gl, TexSlot::CompareFull, tw, th, &px);
                }
            } else if let Ok(mut c) = canvas.lock() {
                c.upload(gl, TexSlot::CompareFull, ref_img.raster_w, ref_img.raster_h, &f.pixels);
            }
            self.gl_cmp_loaded = Some(ref_id);
        }
    }

    fn fit_texture_now(&mut self, ctx: &Context, key: FitKey) {
        let Some(img) = self.current.clone() else {
            return;
        };
        if img.svg.is_some() {
            return; // SVG re-rasterization can be slow: background worker only
        }
        let Some(f) = img.frames.get(key.frame) else {
            return;
        };
        if let Some(pixels) = resample::lanczos3(&f.pixels, img.raster_w, img.raster_h, key.w, key.h) {
            if let (Some(gl), Some(canvas)) = (self.gl.as_ref(), self.gl_canvas.as_ref()) {
                if let Ok(mut c) = canvas.lock() {
                    c.upload(gl, TexSlot::MainFit, key.w, key.h, &pixels);
                    self.gl_fit_loaded = Some(key);
                }
            } else {
                let image = ColorImage {
                    size: [key.w as usize, key.h as usize],
                    pixels,
                };
                let tex = ctx.load_texture("rv-fit", image, TextureOptions::LINEAR);
                self.tex_fit = Some((tex, key));
            }
        }
    }

    fn checker_texture(&mut self, ctx: &Context) -> egui::TextureId {
        if self.checker_tex.is_none() {
            let a = Color32::from_rgb(46, 46, 52);
            let b = Color32::from_rgb(30, 30, 34);
            let mut px = Vec::with_capacity(16 * 16);
            for y in 0..16 {
                for x in 0..16 {
                    px.push(if (x / 8 + y / 8) % 2 == 0 { a } else { b });
                }
            }
            let opts = TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                minification: egui::TextureFilter::Nearest,
                wrap_mode: egui::TextureWrapMode::Repeat,
                mipmap_mode: None,
            };
            self.checker_tex = Some(ctx.load_texture(
                "rv-checker",
                ColorImage {
                    size: [16, 16],
                    pixels: px,
                },
                opts,
            ));
        }
        self.checker_tex.as_ref().map(|t| t.id()).unwrap_or_default()
    }

    /// Decide whether a crisp exact-size raster (Lanczos3 / SVG re-raster) should be shown,
    /// and request it in the background once the view settles.
    fn want_fit_key(&self, img: &Arc<DecodedImage>, dw: u32, dh: u32) -> Option<FitKey> {
        if img.is_animated() {
            return None;
        }
        // Unrotated target size.
        let (tw, th) = if self.view.rotation % 2 == 1 { (dh, dw) } else { (dw, dh) };
        if tw == 0 || th == 0 {
            return None;
        }
        let max = (self.max_texture_side as u32).min(SVG_MAX_RASTER_SIDE);
        if img.svg.is_some() {
            if tw > max || th > max {
                return None;
            }
            if tw == img.raster_w && th == img.raster_h {
                return None;
            }
        } else if tw >= img.raster_w || th >= img.raster_h {
            return None; // magnification or exact: full texture is already pixel-exact
        }
        Some(FitKey {
            image_id: Arc::as_ptr(img) as usize,
            frame: 0,
            w: tw,
            h: th,
        })
    }

    /// Same quality for the compare reference as for the main image: an exact-size Lanczos3
    /// raster when zoomed out, the full texture otherwise (and until the raster is ready).
    fn prepare_compare_slot(&mut self, ctx: &Context, dw: u32, dh: u32, settled: bool) -> (TexSlot, u32, u32) {
        let Some(img) = self.compare_ref.clone() else {
            return (TexSlot::CompareFull, dw, dh);
        };
        let want = self.want_fit_key(&img, dw, dh);
        if let Some(key) = want {
            if self.gl_cmp_fit_loaded.as_ref() == Some(&key) {
                if settled && self.gl_cmp_loaded.is_some() {
                    self.clear_gl_slot(TexSlot::CompareFull);
                }
                return (TexSlot::CompareFit, key.w, key.h);
            }
            if self.cmp_fit_inflight.as_ref() != Some(&key) {
                if settled {
                    self.cmp_fit_inflight = Some(key.clone());
                    let _ = self.resample_tx.send(ResampleJob {
                        slot: TexSlot::CompareFit,
                        key,
                        image: Arc::clone(&img),
                    });
                } else {
                    ctx.request_repaint_after(VIEW_SETTLE);
                }
            }
        } else if settled && self.gl_cmp_fit_loaded.is_some() {
            self.clear_gl_slot(TexSlot::CompareFit);
        }
        self.ensure_compare_texture();
        (TexSlot::CompareFull, img.raster_w, img.raster_h)
    }

    fn sample_pixel_at(&self, px: f32, py: f32, phys: Rect) -> Option<SampledPixel> {
        // No readout from a reduced preview: its pixels are averages, not the file's values.
        let img = self.current.as_ref().filter(|c| !c.is_preview)?;
        let frame = self.anim.frame.min(img.frames.len().saturating_sub(1));
        let f = img.frames.get(frame)?;
        let (rx, ry) = screen_to_source_pixel(px, py, phys, self.view.rotation, img.raster_w, img.raster_h)?;
        let idx = (ry as usize) * (img.raster_w as usize) + (rx as usize);
        let c = *f.pixels.get(idx)?;
        let [r, g, b, a] = unpremultiply_one(c);
        let (lx, ly) = if img.raster_w == img.width && img.raster_h == img.height {
            (rx, ry)
        } else {
            (
                ((rx as f64 / img.raster_w.max(1) as f64) * img.width as f64).floor() as u32,
                ((ry as f64 / img.raster_h.max(1) as f64) * img.height as f64).floor() as u32,
            )
        };
        Some(SampledPixel {
            x: lx.min(img.width.saturating_sub(1)),
            y: ly.min(img.height.saturating_sub(1)),
            r,
            g,
            b,
            a,
        })
    }

    fn draw_canvas(&mut self, ctx: &Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_CANVAS).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                let rect = ui.available_rect_before_wrap();
                let ppp = ctx.pixels_per_point();
                let full_canvas_px = rect.size() * ppp;
                self.cache
                    .set_preview_bounds(full_canvas_px.x.round() as u32, full_canvas_px.y.round() as u32);
                self.canvas_px = if self.compare_mode == CompareMode::SideBySide && self.compare_ref.is_some() {
                    Vec2::new((full_canvas_px.x * 0.5).max(1.0), full_canvas_px.y)
                } else {
                    full_canvas_px
                };
                let resp = ui.allocate_rect(rect, Sense::click_and_drag());

                if self.current.is_none() {
                    self.hovered_pixel = None;
                    if self.current_path.is_some() {
                        self.draw_status_card(ui, rect);
                    } else {
                        self.draw_empty_welcome(ui, rect);
                    }
                    if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                        ui.painter().rect_stroke(
                            rect.shrink(14.0),
                            CornerRadius::same(12),
                            Stroke::new(2.0_f32, ACCENT_UPDATE_FG),
                            StrokeKind::Inside,
                        );
                    }
                    return;
                }

                // Split-wipe divider drag takes priority over canvas panning when near the split line.
                let split_active =
                    self.compare_mode == CompareMode::Split && self.compare_ref.is_some();
                let split_x_logical = rect.left() + rect.width() * self.compare_split;
                let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
                let near_split = split_active
                    && pointer_pos.is_some_and(|p| (p.x - split_x_logical).abs() <= 10.0 && rect.contains(p));
                if split_active {
                    // Judge by where the button went down: a quick grab has already left the
                    // divider by the time the movement counts as a drag.
                    let grabbed = resp.drag_started()
                        && ctx
                            .input(|i| i.pointer.press_origin())
                            .is_some_and(|p| (p.x - split_x_logical).abs() <= 10.0);
                    if grabbed {
                        self.dragging_split = true;
                    }
                    if self.dragging_split {
                        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                            self.compare_split = ((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.03, 0.97);
                        }
                        if resp.drag_stopped() || !ctx.input(|i| i.pointer.primary_down()) {
                            self.dragging_split = false;
                        }
                    }
                } else {
                    self.dragging_split = false;
                }

                if !self.dragging_split {
                    self.handle_canvas_input(ctx, &resp, rect, ppp);
                }
                self.animate_zoom(ctx);

                let Some((iw, ih)) = self.display_dims() else {
                    return;
                };
                let z = self.effective_zoom();
                let dw = (iw * z).round().max(1.0);
                let dh = (ih * z).round().max(1.0);
                if self.view.fit {
                    self.view.pan = Vec2::ZERO;
                }
                self.clamp_pan(dw, dh);

                let side_by_side =
                    self.compare_mode == CompareMode::SideBySide && self.compare_ref.is_some();
                let main_pane = if side_by_side {
                    Rect::from_min_max(Pos2::new(rect.center().x, rect.top()), rect.max)
                } else {
                    rect
                };
                let ref_pane = if side_by_side {
                    Rect::from_min_max(rect.min, Pos2::new(rect.center().x, rect.bottom()))
                } else {
                    rect
                };

                // Snap the image rect to the physical pixel grid => 100% is exactly 1:1.
                let center = (main_pane.center().to_vec2() * ppp) + self.view.pan;
                let x0 = (center.x - dw * 0.5).round();
                let y0 = (center.y - dh * 0.5).round();
                let phys = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(dw, dh));
                let img_rect = Rect::from_min_max(
                    Pos2::new(phys.min.x / ppp, phys.min.y / ppp),
                    Pos2::new(phys.max.x / ppp, phys.max.y / ppp),
                );
                let painter = ui.painter_at(rect);

                // Color picker sampling (zero UI overlaid on the image — displayed in bottom dock).
                if self.color_picker {
                    self.hovered_pixel = pointer_pos.and_then(|p| {
                        if main_pane.contains(p) {
                            self.sample_pixel_at(p.x * ppp, p.y * ppp, phys)
                        } else {
                            None
                        }
                    });
                    if resp.clicked() && !resp.double_clicked() {
                        if let Some(px) = self.hovered_pixel {
                            let shift = ctx.input(|i| i.modifiers.shift);
                            let text = if shift {
                                format!("rgb({}, {}, {})", px.r, px.g, px.b)
                            } else {
                                format!("#{:02X}{:02X}{:02X}", px.r, px.g, px.b)
                            };
                            if self.copy_text(&text) {
                                // Shown next to the live readout, which stays visible.
                                self.picker_copied = Some((text, Instant::now()));
                            }
                        }
                    }
                } else {
                    self.hovered_pixel = None;
                }

                // Crisp exact-size raster when zoomed out (or SVG at any zoom).
                let want = self
                    .current
                    .as_ref()
                    .and_then(|img| self.want_fit_key(img, dw as u32, dh as u32));
                let settled = self.view.last_change.elapsed() >= VIEW_SETTLE || self.view.fit;
                let has_gl = self.gl_canvas.is_some();

                let mut use_fit_slot = false;
                if let Some(key) = want.as_ref() {
                    let has_same_img = if has_gl {
                        self.gl_fit_loaded.as_ref().is_some_and(|k| k.image_id == key.image_id)
                    } else {
                        self.tex_fit.as_ref().is_some_and(|(_, k)| k.image_id == key.image_id)
                    };
                    if !has_same_img && self.view.fit {
                        self.fit_texture_now(ctx, key.clone());
                    }
                    let exact = if has_gl {
                        self.gl_fit_loaded.as_ref() == Some(key)
                    } else {
                        self.tex_fit.as_ref().is_some_and(|(_, k)| k == key)
                    };
                    if !exact && self.fit_inflight.as_ref() != Some(key) {
                        if settled {
                            if let Some(img) = self.current.clone() {
                                self.fit_inflight = Some(key.clone());
                                let _ = self.resample_tx.send(ResampleJob {
                                    slot: TexSlot::MainFit,
                                    key: key.clone(),
                                    image: img,
                                });
                            }
                        } else {
                            ctx.request_repaint_after(VIEW_SETTLE);
                        }
                    }
                    use_fit_slot = if has_gl {
                        self.gl_fit_loaded.as_ref().is_some_and(|k| k.image_id == key.image_id)
                    } else {
                        self.tex_fit.as_ref().is_some_and(|(_, k)| k.image_id == key.image_id)
                    };
                } else if settled {
                    if has_gl && self.gl_fit_loaded.is_some() {
                        self.clear_gl_slot(TexSlot::MainFit);
                    } else if self.tex_fit.is_some() {
                        self.tex_fit = None;
                    }
                }

                let fit_exact_now = want.as_ref().is_some_and(|k| {
                    if has_gl {
                        self.gl_fit_loaded.as_ref() == Some(k)
                    } else {
                        self.tex_fit.as_ref().is_some_and(|(_, f)| f == k)
                    }
                });
                if !use_fit_slot {
                    self.ensure_full_texture(ctx);
                } else if settled && fit_exact_now {
                    if has_gl && self.gl_full_loaded.is_some() {
                        self.clear_gl_slot(TexSlot::MainFull);
                    } else if self.tex_full.is_some() {
                        self.tex_full = None;
                    }
                }

                let has_alpha = self.current.as_ref().is_some_and(|c| c.has_alpha);
                let show_checker = self.workspace.checkerboard && has_alpha;

                if let Some(gl_canvas) = self.gl_canvas.clone() {
                    let main_slot = if use_fit_slot {
                        TexSlot::MainFit
                    } else {
                        TexSlot::MainFull
                    };
                    let (src_w, src_h) = if use_fit_slot {
                        self.gl_fit_loaded
                            .as_ref()
                            .map(|k| (k.w, k.h))
                            .unwrap_or((dw as u32, dh as u32))
                    } else {
                        self.current
                            .as_ref()
                            .map(|c| (c.raster_w, c.raster_h))
                            .unwrap_or((dw as u32, dh as u32))
                    };
                    let nearest = should_use_nearest(
                        self.workspace.interpolation,
                        use_fit_slot,
                        dw as u32,
                        dh as u32,
                        src_w,
                        src_h,
                        self.view.rotation,
                    );
                    let main_ready = gl_canvas.lock().map(|c| c.has_slot(main_slot)).unwrap_or(false);
                    self.image_painted |= main_ready;

                    let compare_ref = self.compare_ref.clone().filter(|_| split_active || side_by_side);
                    if let Some(ref_img) = compare_ref {
                        let (rw, rh) = if self.view.rotation % 2 == 1 {
                            (ref_img.height as f32, ref_img.width as f32)
                        } else {
                            (ref_img.width as f32, ref_img.height as f32)
                        };
                        let rdw = (rw * z).round().max(1.0);
                        let rdh = (rh * z).round().max(1.0);
                        let ref_center = (ref_pane.center().to_vec2() * ppp) + self.view.pan;
                        let ref_phys = Rect::from_min_size(
                            Pos2::new((ref_center.x - rdw * 0.5).round(), (ref_center.y - rdh * 0.5).round()),
                            Vec2::new(rdw, rdh),
                        );
                        let (ref_slot, ref_w, ref_h) =
                            self.prepare_compare_slot(ctx, rdw as u32, rdh as u32, settled);
                        let ref_nearest = should_use_nearest(
                            self.workspace.interpolation,
                            ref_slot == TexSlot::CompareFit,
                            rdw as u32,
                            rdh as u32,
                            ref_w,
                            ref_h,
                            self.view.rotation,
                        );
                        let ref_checker = self.workspace.checkerboard && ref_img.has_alpha;

                        if split_active {
                            let split_px = (rect.left() + rect.width() * self.compare_split) * ppp;
                            let left_clip = Rect::from_min_max(
                                rect.min * ppp,
                                Pos2::new(split_px, rect.max.y * ppp),
                            );
                            let right_clip = Rect::from_min_max(
                                Pos2::new(split_px, rect.min.y * ppp),
                                rect.max * ppp,
                            );
                            painter.add(make_paint_callback(
                                Arc::clone(&gl_canvas),
                                rect,
                                DrawParams {
                                    slot: ref_slot,
                                    phys_rect: ref_phys,
                                    clip_rect: left_clip,
                                    rotation: self.view.rotation,
                                    nearest: ref_nearest,
                                    checker: ref_checker,
                                },
                            ));
                            if main_ready {
                                painter.add(make_paint_callback(
                                    gl_canvas,
                                    rect,
                                    DrawParams {
                                        slot: main_slot,
                                        phys_rect: phys,
                                        clip_rect: right_clip,
                                        rotation: self.view.rotation,
                                        nearest,
                                        checker: show_checker,
                                    },
                                ));
                            }
                            let sx = rect.left() + rect.width() * self.compare_split;
                            painter.line_segment(
                                [Pos2::new(sx, rect.top()), Pos2::new(sx, rect.bottom())],
                                Stroke::new(1.5_f32, ACCENT_UPDATE_FG),
                            );
                        } else {
                            let left_clip = Rect::from_min_max(ref_pane.min * ppp, ref_pane.max * ppp);
                            let right_clip = Rect::from_min_max(main_pane.min * ppp, main_pane.max * ppp);
                            painter.add(make_paint_callback(
                                Arc::clone(&gl_canvas),
                                rect,
                                DrawParams {
                                    slot: ref_slot,
                                    phys_rect: ref_phys,
                                    clip_rect: left_clip,
                                    rotation: self.view.rotation,
                                    nearest: ref_nearest,
                                    checker: ref_checker,
                                },
                            ));
                            if main_ready {
                                painter.add(make_paint_callback(
                                    gl_canvas,
                                    rect,
                                    DrawParams {
                                        slot: main_slot,
                                        phys_rect: phys,
                                        clip_rect: right_clip,
                                        rotation: self.view.rotation,
                                        nearest,
                                        checker: show_checker,
                                    },
                                ));
                            }
                            painter.line_segment(
                                [Pos2::new(rect.center().x, rect.top()), Pos2::new(rect.center().x, rect.bottom())],
                                Stroke::new(1.0_f32, BORDER_SUBTLE),
                            );
                        }
                    } else if main_ready {
                        let clip_px = Rect::from_min_max(rect.min * ppp, rect.max * ppp);
                        painter.add(make_paint_callback(
                            gl_canvas,
                            rect,
                            DrawParams {
                                slot: main_slot,
                                phys_rect: phys,
                                clip_rect: clip_px,
                                rotation: self.view.rotation,
                                nearest,
                                checker: show_checker,
                            },
                        ));
                    }
                } else {
                    // Software/non-GL fallback path
                    if show_checker {
                        let cid = self.checker_texture(ctx);
                        let uv = Rect::from_min_size(Pos2::ZERO, Vec2::new(dw / 16.0, dh / 16.0));
                        let mut mesh = Mesh::with_texture(cid);
                        mesh.add_rect_with_uv(img_rect, uv, Color32::WHITE);
                        painter.add(Shape::mesh(mesh));
                    }
                    let use_fit = if use_fit_slot {
                        self.tex_fit.as_ref().map(|(t, _)| t.id())
                    } else {
                        None
                    };
                    let tex_id = use_fit.or_else(|| self.tex_full.as_ref().map(|t| t.id()));
                    self.image_painted |= tex_id.is_some();
                    if let Some(id) = tex_id {
                        paint_rotated(&painter, id, img_rect, self.view.rotation);
                    }
                }

                if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                    painter.rect_stroke(
                        rect.shrink(1.0),
                        CornerRadius::ZERO,
                        Stroke::new(2.0_f32, ACCENT_UPDATE_FG),
                        StrokeKind::Inside,
                    );
                }

                // Cursor feedback: split handle > color picker crosshair > pan grab.
                if self.dragging_split || near_split {
                    ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                } else if self.color_picker && resp.hovered() {
                    ctx.set_cursor_icon(CursorIcon::Crosshair);
                } else if dw > self.canvas_px.x + 0.5 || dh > self.canvas_px.y + 0.5 {
                    if resp.dragged() {
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                    } else if resp.hovered() {
                        ctx.set_cursor_icon(CursorIcon::Grab);
                    }
                }
            });
    }

    fn handle_canvas_input(&mut self, ctx: &Context, resp: &egui::Response, rect: Rect, ppp: f32) {
        let hover = resp.hovered();
        // Relative to the center of the pane under the cursor (both panes share zoom and pan).
        let side_by_side = self.compare_mode == CompareMode::SideBySide && self.compare_ref.is_some();
        let cursor_rel = ctx
            .input(|i| i.pointer.hover_pos())
            .map(|p| {
                let mut center = rect.center();
                if side_by_side {
                    center.x += rect.width() * if p.x < center.x { -0.25 } else { 0.25 };
                }
                (p - center) * ppp
            })
            .unwrap_or(Vec2::ZERO);

        if resp.dragged() {
            let d = resp.drag_delta() * ppp;
            if d != Vec2::ZERO {
                if self.view.fit {
                    self.view.zoom = self.fit_zoom();
                    self.view.target_zoom = self.view.zoom;
                    self.view.fit = false;
                }
                self.view.pan += d;
                self.view.last_change = Instant::now();
            }
        }

        // With the color picker on, clicks belong to the picker.
        if resp.double_clicked() && !self.color_picker {
            if self.view.fit && (self.fit_zoom() - 1.0).abs() > 0.001 {
                self.set_zoom_at(1.0, cursor_rel, true);
            } else {
                self.set_fit();
            }
        }

        if !hover {
            return;
        }
        let (scroll_y, zoom_delta, ctrl) = ctx.input(|i| (i.raw_scroll_delta.y, i.zoom_delta(), i.modifiers.ctrl));
        if (zoom_delta - 1.0).abs() > 1e-4 {
            // Ctrl+wheel / pinch always zooms.
            self.zoom_step(zoom_delta, cursor_rel);
            return;
        }
        if scroll_y == 0.0 || ctrl {
            return;
        }
        match self.workspace.wheel_mode {
            WheelMode::Zoom => {
                let factor = 1.0018_f32.powf(scroll_y).clamp(0.5, 2.0);
                self.zoom_step(factor, cursor_rel);
            }
            WheelMode::Navigate => {
                self.wheel_accum += scroll_y;
                if self.wheel_accum.abs() >= 40.0 {
                    let dir = if self.wheel_accum > 0.0 { -1 } else { 1 };
                    self.wheel_accum = 0.0;
                    self.open_sibling(dir);
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Bottom control bar (never overlaps the image)
    // ------------------------------------------------------------------

    fn info_line(&self) -> String {
        if let Some(err) = self.load_error.as_ref() {
            let short: String = err.chars().take(80).collect();
            return if self.is_en() {
                format!("Failed to open · {short}")
            } else {
                format!("開けませんでした · {short}")
            };
        }
        let Some(img) = self.current.as_ref() else {
            return if self.current_path.is_some() {
                self.tr("読み込み中…", "Loading…").to_string()
            } else {
                String::new()
            };
        };
        let loading = self
            .current_path
            .as_deref()
            .is_some_and(|p| !same_path(p, &img.path));
        if loading {
            return self.tr("読み込み中…", "Loading…").to_string();
        }
        let mut s = format!(
            "{}×{} · {} · {}",
            img.width,
            img.height,
            if img.meta.decoder == RAW_PREVIEW {
                self.tr("RAW（埋め込みプレビュー）", "RAW (embedded preview)")
            } else {
                img.format.label()
            },
            human_size(img.file_size)
        );
        if img.is_animated() {
            s.push_str(&format!(" · {}f", img.frames.len()));
        }
        s
    }

    fn draw_bottom_dock(&mut self, ctx: &Context) {
        egui::TopBottomPanel::bottom("viewer_dock")
            .frame(
                egui::Frame::new()
                    .fill(BG_DOCK)
                    .inner_margin(Margin::symmetric(12, 8))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
            )
            .show(ctx, |ui| {
                let row_h = 40.0;
                let (row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::hover());
                let en = self.is_en();
                let animated = self.is_animated();
                let has_img = self.current.is_some();
                let has_siblings = self.siblings.len() > 1;

                // --- CENTER group width is fixed; it stays centered when possible ---
                let btn = 34.0;
                let gap = 6.0;
                let fit_w = 64.0;
                let n_btn = if animated { 5.0 } else { 4.0 };
                let center_w = btn * n_btn + fit_w + gap * n_btn;
                let left_min = 118.0;
                // Right group: sidebar and menu always; compare, picker and checkerboard drop out
                // (last one first) when the window is too narrow. All of them stay in the menu.
                let right_btn = 32.0;
                let right_gap = 6.0;
                let has_update = self.available_update.is_some();
                let pill_w = if has_update { 28.0 + right_gap + 2.0 } else { 0.0 };
                let right_room = row_rect.width() - left_min - center_w - 24.0 - pill_w;
                let right_n = (((right_room + right_gap) / (right_btn + right_gap)).floor()).clamp(2.0, 5.0);
                let right_min = right_n * right_btn + (right_n - 1.0) * right_gap + pill_w + 12.0;
                let mut cx = row_rect.center().x;
                cx = cx.max(row_rect.left() + left_min + center_w * 0.5);
                cx = cx.min(row_rect.right() - right_min - center_w * 0.5);
                let center_rect =
                    Rect::from_center_size(Pos2::new(cx, row_rect.center().y), Vec2::new(center_w, row_h));
                let left_rect = Rect::from_min_max(
                    row_rect.min,
                    Pos2::new(center_rect.left() - 12.0, row_rect.bottom()),
                );
                // Right zone: from the center group's right edge to the window edge (dynamic).
                let right_rect = Rect::from_min_max(
                    Pos2::new(center_rect.right() + 12.0, row_rect.top()),
                    row_rect.max,
                );

                // --- LEFT: open · filename · [3 / 128] · info / transient notice ---
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(left_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if icon_button(
                            ui,
                            Vec2::splat(32.0),
                            if en { "Open image (Ctrl+O)" } else { "画像を開く (Ctrl+O)" },
                            false,
                            true,
                            draw_folder_icon,
                        )
                        .clicked()
                        {
                            self.open_file_dialog_async();
                        }

                        let counter = match (self.sibling_index, self.siblings.len()) {
                            (Some(i), n) if n > 1 => Some(format!("{} / {}", i + 1, n)),
                            _ => None,
                        };
                        let notice = self.status_notice.as_ref().and_then(|n| {
                            (n.created_at.elapsed() < n.duration).then(|| n.message.clone())
                        });
                        if notice.is_some() {
                            ctx.request_repaint_after(Duration::from_millis(150));
                        } else {
                            self.status_notice = None;
                        }
                        let hovering_drop = ctx.input(|i| !i.raw.hovered_files.is_empty());
                        let sampled = if self.color_picker { self.hovered_pixel } else { None };
                        let yields = self.status_notice.as_ref().is_some_and(|n| n.behind_picker);
                        let notice = notice.filter(|_| !(yields && sampled.is_some()));
                        let copied = self
                            .picker_copied
                            .as_ref()
                            .filter(|(_, at)| at.elapsed() < Duration::from_millis(1500))
                            .map(|(text, _)| text.clone());
                        if copied.is_some() {
                            ctx.request_repaint_after(Duration::from_millis(150));
                        }
                        let (info, info_col) = if hovering_drop {
                            (self.tr("ドロップして開く", "Drop to open").to_string(), ACCENT_UPDATE_FG)
                        } else if let Some(n) = notice {
                            (n, ACCENT_UPDATE_FG)
                        } else if let Some(px) = sampled {
                            let mut s = if px.a < 255 {
                                format!(
                                    "({},{}) #{:02X}{:02X}{:02X} rgba({},{},{},{})",
                                    px.x, px.y, px.r, px.g, px.b, px.r, px.g, px.b, px.a
                                )
                            } else {
                                format!(
                                    "({},{}) #{:02X}{:02X}{:02X} rgb({},{},{})",
                                    px.x, px.y, px.r, px.g, px.b, px.r, px.g, px.b
                                )
                            };
                            if let Some(text) = copied {
                                s = if en {
                                    format!("Copied {text} · {s}")
                                } else {
                                    format!("{text} をコピー · {s}")
                                };
                            }
                            (s, ACCENT_UPDATE_FG)
                        } else if self.compare_mode != CompareMode::Off {
                            let ref_name = self
                                .compare_ref_path
                                .as_deref()
                                .map(|p| elide_middle(&file_name(p), 18))
                                .unwrap_or_else(|| "…".into());
                            let cur_name = self
                                .current_path
                                .as_deref()
                                .map(|p| elide_middle(&file_name(p), 18))
                                .unwrap_or_default();
                            let mode_lbl = match (self.compare_mode, en) {
                                (CompareMode::Split, true) => "Split",
                                (CompareMode::Split, false) => "分割比較",
                                (CompareMode::SideBySide, true) => "Side-by-side",
                                (CompareMode::SideBySide, false) => "並列比較",
                                _ => "",
                            };
                            let sides = if en {
                                format!("{mode_lbl} · L: {ref_name} | R: {cur_name}")
                            } else {
                                format!("{mode_lbl} · 左: {ref_name} | 右: {cur_name}")
                            };
                            (sides, ACCENT_UPDATE_FG)
                        } else if self.load_error.is_some() {
                            (self.info_line(), ACCENT_ERR)
                        } else {
                            (self.info_line(), TEXT_SECONDARY)
                        };

                        let font_counter = FontId::monospace(11.5);
                        let font_info = if sampled.is_some() {
                            FontId::monospace(11.5)
                        } else {
                            FontId::proportional(11.5)
                        };
                        let swatch_w = if sampled.is_some() { 18.0 } else { 0.0 };
                        let counter_w = counter
                            .as_ref()
                            .map(|c| ui.fonts(|f| f.layout_no_wrap(c.clone(), font_counter.clone(), TEXT_SECONDARY).size().x) + 8.0)
                            .unwrap_or(0.0);
                        let info_w = ui
                            .fonts(|f| f.layout_no_wrap(info.clone(), font_info.clone(), info_col).size().x)
                            .min(340.0)
                            + swatch_w;
                        let avail = ui.available_width();
                        let name_w = (avail - counter_w - info_w - 20.0).max(40.0);

                        if let Some(path) = self.current_path.as_ref() {
                            let name = file_name(path);
                            let full = path.to_string_lossy().to_string();
                            ui.allocate_ui_with_layout(
                                Vec2::new(name_w, row_h),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(name).size(13.0).color(TEXT_PRIMARY))
                                            .truncate(),
                                    )
                                    .on_hover_text(full);
                                },
                            );
                        } else {
                            ui.label(RichText::new("RustViewer").size(13.0).color(TEXT_SECONDARY));
                        }
                        if let Some(c) = counter {
                            draw_inline_pill(ui, &c, BG_SURFACE, TEXT_SECONDARY, BORDER_SUBTLE);
                        }
                        if let Some(px) = sampled {
                            let (sw_rect, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                            ui.painter().rect_filled(
                                sw_rect,
                                CornerRadius::same(3),
                                Color32::from_rgb(px.r, px.g, px.b),
                            );
                            ui.painter().rect_stroke(
                                sw_rect,
                                CornerRadius::same(3),
                                Stroke::new(1.0_f32, BORDER_SUBTLE),
                                StrokeKind::Inside,
                            );
                        }
                        if !info.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(info).font(font_info).color(info_col))
                                    .truncate(),
                            );
                        }
                    },
                );

                // --- CENTER: ← | ⟲ | (⏯) | Fit/100% | ⟳ | → ---
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(center_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        if icon_button(
                            ui,
                            Vec2::splat(btn),
                            if en { "Previous image (←)" } else { "前の画像 (←)" },
                            false,
                            has_siblings,
                            draw_prev_track_icon,
                        )
                        .clicked()
                        {
                            self.open_sibling(-1);
                        }
                        if icon_button(
                            ui,
                            Vec2::splat(btn),
                            if en { "Rotate left 90° (Shift+R / L)" } else { "左に90°回転 (Shift+R / L)" },
                            false,
                            has_img,
                            |p, c, col| draw_rotate_icon(p, c, col, false),
                        )
                        .clicked()
                        {
                            self.rotate(false);
                        }
                        if animated {
                            let playing = self.anim.playing;
                            if icon_button(
                                ui,
                                Vec2::splat(btn),
                                if en {
                                    "Play / Pause animation (Space) · step with , ."
                                } else {
                                    "アニメーション再生 / 一時停止 (Space) · , . でコマ送り"
                                },
                                false,
                                true,
                                move |p, c, col| draw_play_icon(p, c, col, playing),
                            )
                            .clicked()
                            {
                                self.toggle_anim();
                            }
                        }
                        let z = self.effective_zoom();
                        let label = if self.view.fit {
                            if en { "Fit".to_string() } else { "全体".to_string() }
                        } else {
                            format!("{:.0}%", z * 100.0)
                        };
                        let exact = !self.view.fit && (z - 1.0).abs() < 0.0005;
                        if centered_text_button(
                            ui,
                            Vec2::new(fit_w, 28.0),
                            &label,
                            11.5,
                            if exact { ACCENT_UPDATE_BG } else { BG_SURFACE },
                            BG_HOVER,
                            if exact { ACCENT_UPDATE_FG } else { TEXT_PRIMARY },
                            Stroke::new(1.0_f32, if exact { ACCENT_UPDATE_BORDER } else { BORDER_SUBTLE }),
                        )
                        .on_hover_text(if en {
                            "Toggle Fit ↔ 100% (pixel-exact 1:1) · F / 1 · double-click"
                        } else {
                            "全体表示 ↔ 100%（画素等倍 1:1）を切替 · F / 1 · ダブルクリック"
                        })
                        .clicked()
                        {
                            if self.view.fit && (self.fit_zoom() - 1.0).abs() > 0.001 {
                                self.set_zoom_at(1.0, Vec2::ZERO, true);
                            } else {
                                self.set_fit();
                            }
                        }
                        if icon_button(
                            ui,
                            Vec2::splat(btn),
                            if en { "Rotate right 90° (R)" } else { "右に90°回転 (R)" },
                            false,
                            has_img,
                            |p, c, col| draw_rotate_icon(p, c, col, true),
                        )
                        .clicked()
                        {
                            self.rotate(true);
                        }
                        if icon_button(
                            ui,
                            Vec2::splat(btn),
                            if en { "Next image (→)" } else { "次の画像 (→)" },
                            false,
                            has_siblings,
                            draw_next_track_icon,
                        )
                        .clicked()
                        {
                            self.open_sibling(1);
                        }
                    },
                );

                // --- RIGHT: [↑ vX.Y.Z] | checker | ••• | sidebar ---
                let compact_update = right_rect.width() < right_min - pill_w + 132.0;
                ui.allocate_new_ui(
                    egui::UiBuilder::new()
                        .max_rect(right_rect)
                        .layout(Layout::right_to_left(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icon_button(
                            ui,
                            Vec2::splat(32.0),
                            if en { "Toggle sidebar (Tab / Ctrl+P)" } else { "サイドバーを開閉 (Tab / Ctrl+P)" },
                            self.sidebar_open,
                            true,
                            draw_sidebar_toggle_icon,
                        )
                        .clicked()
                        {
                            self.sidebar_open = !self.sidebar_open;
                        }

                        let opts_id = Id::new("rustviewer_options_popup");
                        let opts_resp = icon_button(
                            ui,
                            Vec2::splat(32.0),
                            if en { "Options" } else { "オプション" },
                            ui.memory(|m| m.is_popup_open(opts_id)),
                            true,
                            move |p, c, col| {
                                draw_dots_icon(p, c, col);
                                if has_update {
                                    let dot = Pos2::new(c.x + 10.5, c.y - 9.5);
                                    p.circle_filled(dot, 3.2, ACCENT_UPDATE_FG);
                                    p.circle_stroke(dot, 3.2, Stroke::new(1.2_f32, BG_DOCK));
                                }
                            },
                        );
                        if opts_resp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(opts_id));
                        }
                        egui::popup_above_or_below_widget(
                            ui,
                            opts_id,
                            &opts_resp,
                            egui::AboveOrBelow::Above,
                            egui::PopupCloseBehavior::CloseOnClickOutside,
                            |ui| {
                                // Small windows: the menu scrolls instead of covering the dock.
                                // The feedback row stays below the scroll area so it is always in view.
                                const FOOTER_H: f32 = 44.0;
                                let room = (opts_resp.rect.top() - 28.0 - FOOTER_H).max(160.0);
                                egui::ScrollArea::vertical()
                                    .max_height(room)
                                    .min_scrolled_height(room)
                                    .auto_shrink([true, true])
                                    .show(ui, |ui| self.draw_options_menu(ui));
                                self.draw_menu_footer(ui);
                            },
                        );

                        if right_n >= 5.0 {
                        let checker_on = self.workspace.checkerboard;
                        if icon_button(
                            ui,
                            Vec2::splat(32.0),
                            if en {
                                "Transparency checkerboard (T)"
                            } else {
                                "透過チェッカー背景 (T)"
                            },
                            checker_on,
                            true,
                            draw_checker_icon,
                        )
                        .clicked()
                        {
                            self.workspace.checkerboard = !checker_on;
                            self.workspace_dirty = true;
                        }
                        }

                        if right_n >= 3.0 {
                        if icon_button(
                            ui,
                            Vec2::splat(32.0),
                            if en {
                                "Compare 2 images (V: split/side-by-side · Shift+V: pin reference)"
                            } else {
                                "2枚を比較 (V: 分割/並列 · Shift+V: 現在の画像を比較元に固定)"
                            },
                            self.compare_mode != CompareMode::Off,
                            has_img,
                            draw_compare_icon,
                        )
                        .clicked()
                        {
                            self.cycle_compare_mode(ctx);
                        }
                        }

                        if right_n >= 4.0 {
                        if icon_button(
                            ui,
                            Vec2::splat(32.0),
                            if en {
                                "Color picker / pixel RGB (I · click copies #HEX)"
                            } else {
                                "カラーピッカー / 画素 RGB 読取 (I · クリックで #HEX コピー)"
                            },
                            self.color_picker,
                            has_img,
                            draw_eyedropper_icon,
                        )
                        .clicked()
                        {
                            self.toggle_color_picker();
                        }
                        }

                        if let Some(rel) = self.available_update.as_ref() {
                            ui.add_space(2.0);
                            let tip = if en {
                                format!("RustViewer {} is available (click to update)", rel.tag_name)
                            } else {
                                format!("新しいバージョン {} が利用可能です（クリックして更新）", rel.tag_name)
                            };
                            if update_dock_pill(ui, &rel.tag_name, compact_update)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                self.show_update_modal = true;
                            }
                        }
                    },
                );
            });
    }

    fn draw_menu_footer(&self, ui: &mut egui::Ui) {
        let en = self.is_en();
        ui.spacing_mut().item_spacing.y = 3.0;
        menu_divider(ui);
        if menu_action_row(ui, if en { "Send feedback" } else { "フィードバックを送る" }, Some("↗"), None, true)
            .on_hover_text(if en { "Opens the feedback page in your browser" } else { "ブラウザーでフィードバックページを開きます" })
            .clicked()
        {
            updater::open_url(&updater::feedback_url(en));
            ui.close_menu();
        }
    }

    fn draw_options_menu(&mut self, ui: &mut egui::Ui) {
        let en = self.is_en();
        ui.set_width(292.0);
        ui.spacing_mut().item_spacing.y = 3.0;

        ui.horizontal(|ui| {
            ui.label(RichText::new("RustViewer").size(12.5).strong().color(TEXT_PRIMARY));
            ui.label(
                RichText::new(format!("v{CURRENT_VERSION}"))
                    .monospace()
                    .size(11.0)
                    .color(TEXT_DISABLED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let idx = if en { 1 } else { 0 };
                if let Some(n) = menu_segmented_control(ui, &["日本語", "EN"], idx, 96.0, 22.0) {
                    let lang = if n == 1 { AppLanguage::En } else { AppLanguage::Ja };
                    if lang != self.workspace.language {
                        self.workspace.language = lang;
                        updater::set_english(lang == AppLanguage::En);
                        self.workspace_dirty = true;
                        self.workspace.save_async();
                    }
                }
            });
        });

        menu_divider(ui);
        menu_section_label(ui, if en { "VIEW" } else { "表示" });

        let seg_row = |ui: &mut egui::Ui, label: &str, labels: &[&str], idx: usize| -> Option<usize> {
            let mut out = None;
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(label).size(12.0).color(TEXT_SECONDARY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    out = menu_segmented_control(ui, labels, idx, 150.0, 24.0);
                });
            });
            out
        };

        let wheel_idx = if self.workspace.wheel_mode == WheelMode::Zoom { 0 } else { 1 };
        let wheel_labels: [&str; 2] = if en { ["Zoom", "Prev/Next"] } else { ["ズーム", "前後切替"] };
        if let Some(n) = seg_row(ui, if en { "Mouse wheel" } else { "ホイール" }, &wheel_labels, wheel_idx) {
            self.workspace.wheel_mode = if n == 0 { WheelMode::Zoom } else { WheelMode::Navigate };
            self.workspace_dirty = true;
        }
        ui.add_space(2.0);
        let interp_idx = if self.workspace.interpolation == Interpolation::Smooth { 0 } else { 1 };
        let interp_labels: [&str; 2] = if en { ["Smooth", "Nearest"] } else { ["スムーズ", "ニアレスト"] };
        if let Some(n) = seg_row(ui, if en { "Upscale (N)" } else { "拡大補間 (N)" }, &interp_labels, interp_idx) {
            let want = if n == 0 { Interpolation::Smooth } else { Interpolation::Nearest };
            if want != self.workspace.interpolation {
                self.toggle_interpolation();
            }
        }

        if menu_toggle_row(
            ui,
            if en { "Transparency checkerboard" } else { "透過チェッカー背景" },
            &mut self.workspace.checkerboard,
            if en {
                "Show a checkerboard behind transparent pixels (T)"
            } else {
                "透過部分の背面に市松模様を表示します (T)"
            },
        ) {
            self.workspace_dirty = true;
        }

        if menu_toggle_row(
            ui,
            if en { "Color picker (pixel RGB)" } else { "カラーピッカー（画素 RGB）" },
            &mut self.color_picker,
            if en {
                "Read cursor RGB/#HEX in the bottom dock; click to copy (I)"
            } else {
                "カーソル下の座標と #HEX / RGB を下ドックに表示し、クリックでコピーします (I)"
            },
        ) && !self.color_picker
        {
            self.hovered_pixel = None;
        }

        let cmp_label = match (self.compare_mode, en) {
            (CompareMode::Off, true) => "Compare 2 images",
            (CompareMode::Off, false) => "2枚を比較表示",
            (CompareMode::Split, true) => "Compare: Split → Side-by-side",
            (CompareMode::Split, false) => "比較中: 分割 → 並べて比較",
            (CompareMode::SideBySide, true) => "Exit compare mode",
            (CompareMode::SideBySide, false) => "比較モードを終了",
        };
        if menu_action_row(ui, cmp_label, Some("V"), None, self.current.is_some()).clicked() {
            let ctx = ui.ctx().clone();
            self.cycle_compare_mode(&ctx);
            ui.close_menu();
        }
        if menu_action_row(
            ui,
            if en { "Pin current as compare reference" } else { "この画像を比較元に固定" },
            Some("Shift+V"),
            None,
            self.current.is_some(),
        )
        .clicked()
        {
            let ctx = ui.ctx().clone();
            self.pin_compare_reference(&ctx);
            ui.close_menu();
        }

        menu_divider(ui);
        menu_section_label(ui, if en { "PREFERENCES" } else { "基本設定" });

        if menu_toggle_row(
            ui,
            if en { "Single-instance window" } else { "既存のウィンドウで開く" },
            &mut self.workspace.single_instance,
            if en {
                "ON: Images opened from Explorer reuse this window\nOFF: Every launch opens a new window (--new-window also works)"
            } else {
                "ON: エクスプローラー等から開いた画像を同じウィンドウで即切替\nOFF: 起動ごとに新しいウィンドウ（--new-window でも可）"
            },
        ) {
            self.single_instance_enabled
                .store(self.workspace.single_instance, Ordering::Relaxed);
            self.workspace_dirty = true;
            self.workspace.save_async();
        }

        if menu_toggle_row(
            ui,
            if en { "Check updates on launch" } else { "起動時にアップデートを確認" },
            &mut self.workspace.auto_check_updates,
            if en {
                "ON: Quietly check GitHub Releases 1.5 s after startup\nOFF: Manual check only"
            } else {
                "ON: 起動 1.5 秒後にバックグラウンドで新バージョンを確認します\nOFF: 手動確認のみ"
            },
        ) {
            self.workspace_dirty = true;
            self.workspace.save_async();
        }

        if self.current_path.is_some() {
            menu_divider(ui);
            menu_section_label(ui, if en { "FILE" } else { "ファイル" });
            if menu_action_row(ui, if en { "Copy image" } else { "画像をコピー" }, Some("Ctrl+C"), None, self.current.is_some()).clicked() {
                self.copy_image_to_clipboard();
                ui.close_menu();
            }
            if menu_action_row(ui, if en { "Copy full path" } else { "フルパスをコピー" }, Some("Ctrl+Shift+C"), None, true).clicked() {
                self.copy_path_to_clipboard();
                ui.close_menu();
            }
            if menu_action_row(ui, if en { "Show in Explorer" } else { "エクスプローラーで表示" }, Some("↗"), None, true).clicked() {
                self.reveal_in_explorer();
                ui.close_menu();
            }
            if menu_action_row(ui, if en { "Move to Recycle Bin" } else { "ゴミ箱へ移動" }, Some("Del"), Some(ACCENT_ERR), true)
                .on_hover_text(if en { "Undoable: restore from the Recycle Bin" } else { "ごみ箱から元に戻せます" })
                .clicked()
            {
                ui.close_menu();
                self.delete_current();
            }
        }

        if !self.workspace.recent_files.is_empty() {
            menu_divider(ui);
            menu_section_label(ui, if en { "RECENT" } else { "最近開いた画像" });
            let recents: Vec<String> = self.workspace.recent_files.iter().take(5).cloned().collect();
            for path_str in recents {
                let p = PathBuf::from(&path_str);
                let folder = parent_folder_name(&p);
                if menu_action_row(ui, &elide_middle(&file_name(&p), 30), Some(&elide_middle(&folder, 18)), None, true)
                    .on_hover_text(&path_str)
                    .clicked()
                {
                    self.open_image(p);
                    ui.close_menu();
                }
            }
        }

        menu_divider(ui);
        menu_section_label(ui, if en { "SYSTEM" } else { "システム" });

        #[cfg(target_os = "windows")]
        {
            if crate::win_assoc::is_registered_for_current_exe() {
                if menu_action_row(ui, if en { "Default Apps settings" } else { "既定のアプリ設定を開く" }, Some("↗"), None, true)
                    .on_hover_text(if en { "Open Windows Default Apps for RustViewer" } else { "Windows の「既定のアプリ」で RustViewer を開きます" })
                    .clicked()
                {
                    let _ = crate::win_assoc::register_current_exe();
                    crate::win_assoc::open_default_apps_settings();
                    ui.close_menu();
                }
                if menu_action_row(ui, if en { "Unregister Open With" } else { "「プログラムから開く」登録を解除" }, None, Some(TEXT_SECONDARY), true).clicked() {
                    crate::win_assoc::unregister();
                    let msg = self.tr("Windows のアプリ登録を解除しました", "Unregistered from Windows Open With").to_string();
                    self.show_notice(msg);
                    ui.close_menu();
                }
            } else if menu_action_row(ui, if en { "Register Open With / Default App" } else { "既定のアプリ / プログラムから開くに登録" }, Some("+"), None, true)
                .on_hover_text(if en {
                    "Per-user (HKCU, no admin) registration for Explorer Open With and Default Apps"
                } else {
                    "管理者権限なし（HKCU）で Explorer の「プログラムから開く」と「既定のアプリ」に登録します"
                })
                .clicked()
            {
                match crate::win_assoc::register_current_exe() {
                    Ok(()) => {
                        let msg = self.tr("Windows のアプリ一覧に登録しました", "Registered in Windows Open With").to_string();
                        self.show_notice(msg);
                        crate::win_assoc::open_default_apps_settings();
                    }
                    Err(err) => {
                        let msg = if en { format!("Registration failed: {err}") } else { format!("登録失敗: {err}") };
                        self.show_notice(msg);
                    }
                }
                ui.close_menu();
            }
        }

        if menu_action_row(ui, if en { "New window" } else { "新しいウィンドウを開く" }, Some("↗"), None, true)
            .on_hover_text(if en { "Launch another RustViewer window to compare images" } else { "別ウィンドウで RustViewer を起動して画像を並べて比較します" })
            .clicked()
        {
            if let Ok(exe) = std::env::current_exe() {
                let mut cmd = std::process::Command::new(exe);
                cmd.arg("--new-window");
                if let Some(p) = self.current_path.as_ref() {
                    cmd.arg(p);
                }
                let _ = cmd.spawn();
            }
            ui.close_menu();
        }

        if self.update_checking {
            menu_action_row(ui, if en { "Checking for updates..." } else { "アップデートを確認中..." }, None, Some(TEXT_DISABLED), false);
        } else if let Some(rel) = self.available_update.as_ref() {
            let tag = rel.tag_name.clone();
            if menu_update_highlight_row(ui, if en { "Update available" } else { "アップデートがあります" }, &tag).clicked() {
                self.show_update_modal = true;
                ui.close_menu();
            }
        } else if menu_action_row(ui, if en { "Check for updates" } else { "アップデートを確認" }, Some(&format!("v{CURRENT_VERSION}")), None, true)
            .on_hover_text(if en { "Check GitHub Releases for a newer version" } else { "GitHub Releases の最新バージョンを確認します" })
            .clicked()
        {
            self.start_update_check(ui.ctx().clone(), true, Duration::ZERO);
            ui.close_menu();
        }

        if menu_action_row(ui, if en { "Keyboard shortcuts" } else { "ショートカット一覧" }, Some("?"), None, true).clicked() {
            self.show_shortcuts_modal = true;
            ui.close_menu();
        }
    }

    // ------------------------------------------------------------------
    // Right sidebar: Memo / Prompt  +  Details / Metadata
    // ------------------------------------------------------------------

    fn draw_right_sidebar(&mut self, ctx: &Context) {
        let anim = ctx.animate_bool_with_time(Id::new("rustviewer_sidebar"), self.sidebar_open, 0.16);
        if anim <= 0.005 {
            return;
        }
        let eased = 1.0 - (1.0 - anim).powi(3);
        let target_width = self.workspace.sidebar_width.clamp(280.0, 620.0);
        let animated_width = (target_width * eased).max(16.0);
        let panel = egui::SidePanel::right("viewer_sidebar").frame(
            egui::Frame::new()
                .fill(BG_DOCK)
                .inner_margin(Margin::same(12))
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
        );
        let panel = if anim > 0.99 {
            panel.resizable(true).default_width(target_width).width_range(280.0..=620.0)
        } else {
            panel.resizable(false).exact_width(animated_width)
        };

        let response = panel.show(ctx, |ui| {
            if ui.available_width() < 200.0 {
                return;
            }
            let en = self.is_en();
            let idx = if self.sidebar_tab == SidebarTab::Memo { 0 } else { 1 };
            let labels: [&str; 2] = if en { ["Memo / Prompt", "Details"] } else { ["メモ / プロンプト", "詳細情報"] };
            if let Some(n) = menu_segmented_control(ui, &labels, idx, ui.available_width(), 30.0) {
                self.sidebar_tab = if n == 0 { SidebarTab::Memo } else { SidebarTab::Details };
            }
            ui.add_space(10.0);
            match self.sidebar_tab {
                SidebarTab::Memo => self.draw_memo_tab(ctx, ui),
                SidebarTab::Details => self.draw_details_tab(ui),
            }
        });

        if anim > 0.99 {
            let w = response.response.rect.width();
            if (w - self.workspace.sidebar_width).abs() > 2.0 {
                self.workspace.sidebar_width = w;
                self.workspace_dirty = true;
            }
        }
    }

    fn draw_memo_tab(&mut self, ctx: &Context, ui: &mut egui::Ui) {
        let en = self.is_en();
        let path_owned = self.current_path.clone();

        // Notes saved for OTHER images in this folder.
        let others: Vec<(PathBuf, String, String)> = self
            .siblings
            .iter()
            .filter(|p| path_owned.as_deref().is_none_or(|c| !same_path(p, c)))
            .filter_map(|p| {
                let t = self.workspace.non_empty_note_for(p)?;
                Some((p.clone(), file_name(p), t.to_string()))
            })
            .collect();
        if others.is_empty() {
            self.memo_scope = MemoScope::Current;
        } else {
            let idx = if self.memo_scope == MemoScope::Current { 0 } else { 1 };
            let other_label = if en {
                format!("Folder ({})", others.len())
            } else {
                format!("同フォルダ ({})", others.len())
            };
            let cur_label = if en { "This image" } else { "この画像" };
            if let Some(n) = menu_segmented_control(ui, &[cur_label, &other_label], idx, ui.available_width(), 26.0) {
                self.memo_scope = if n == 0 { MemoScope::Current } else { MemoScope::FolderOthers };
            }
            ui.add_space(8.0);
        }

        if self.memo_scope == MemoScope::FolderOthers && !others.is_empty() {
            let mut copy_req: Option<(PathBuf, String, String)> = None;
            let mut open_req: Option<PathBuf> = None;
            ScrollArea::vertical()
                .id_salt("folder_notes_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    for (i, (p, name, text)) in others.iter().enumerate() {
                        egui::Frame::new()
                            .fill(BG_SURFACE)
                            .corner_radius(CornerRadius::same(8))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let bw = 52.0;
                                    let name_w = (ui.available_width() - bw * 2.0 - 12.0).max(60.0);
                                    ui.allocate_ui_with_layout(Vec2::new(name_w, 24.0), Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(egui::Label::new(RichText::new(name).size(12.0).strong().color(TEXT_PRIMARY)).truncate())
                                            .on_hover_text(p.to_string_lossy());
                                    });
                                    if centered_text_button(ui, Vec2::new(bw, 24.0), if en { "Open" } else { "開く" }, 11.5, BG_DOCK, BG_HOVER, TEXT_SECONDARY, Stroke::new(1.0_f32, BORDER_SUBTLE)).clicked() {
                                        open_req = Some(p.clone());
                                    }
                                    if centered_text_button(ui, Vec2::new(bw, 24.0), if en { "Copy" } else { "コピー" }, 11.5, BG_DOCK, BG_HOVER, TEXT_PRIMARY, Stroke::new(1.0_f32, BORDER_SUBTLE)).clicked() {
                                        copy_req = Some((p.clone(), name.clone(), text.clone()));
                                    }
                                });
                                ui.add_space(2.0);
                                let mut ro: &str = text.as_str();
                                TextEdit::multiline(&mut ro)
                                    .id(Id::new(("other_note_ro", i)))
                                    .frame(false)
                                    .font(FontId::proportional(12.5))
                                    .desired_rows(text.lines().count().clamp(1, 12))
                                    .desired_width(ui.available_width())
                                    .show(ui);
                            });
                    }
                });
            if let Some((p, name, text)) = copy_req {
                if self.copy_text(&format_note_for_copy(Some(&p), &text)) {
                    let msg = if en { format!("Copied: {name}") } else { format!("コピー: {name}") };
                    self.show_notice(msg);
                }
            }
            if let Some(p) = open_req {
                if let Some(i) = self.siblings.iter().position(|s| same_path(s, &p)) {
                    self.open_sibling_at(i);
                    self.memo_scope = MemoScope::Current;
                }
            }
            return;
        }

        // Detect IME events BEFORE the TextEdit so the Enter that confirms a Japanese
        // conversion never inserts a newline.
        let (had_ime_event, shift_held) = ctx.input(|i| {
            let mut saw = false;
            for ev in &i.events {
                if let Event::Ime(e) = ev {
                    saw = true;
                    match e {
                        ImeEvent::Enabled => self.ime_composing = true,
                        ImeEvent::Preedit(s) => {
                            if s.is_empty() {
                                self.ime_composing = false;
                                self.last_ime_commit = Some(Instant::now());
                            } else {
                                self.ime_composing = true;
                            }
                        }
                        ImeEvent::Commit(_) | ImeEvent::Disabled => {
                            self.ime_composing = false;
                            self.last_ime_commit = Some(Instant::now());
                        }
                    }
                }
            }
            (saw, i.modifiers.shift)
        });
        let recently_committed = self
            .last_ime_commit
            .is_some_and(|t| t.elapsed() < Duration::from_millis(300));
        let suppress_plain_enter = self.ime_composing || had_ime_event || recently_committed;
        let return_shortcut = if shift_held {
            Some(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
        } else if suppress_plain_enter {
            None
        } else {
            Some(KeyboardShortcut::new(Modifiers::NONE, Key::Enter))
        };

        let btn_row_h = 34.0;
        let gap = 10.0;
        let ai_prompt = self.current.as_ref().and_then(|c| ai_prompt_of(c));
        let extra_row = if ai_prompt.is_some() { btn_row_h + 8.0 } else { 0.0 };
        let box_h = (ui.available_height() - btn_row_h - gap - extra_row).max(120.0);
        let inner_h = (box_h - 22.0).max(96.0);
        let edit_id = Id::new("rustviewer_memo_text_edit");
        if self.memo_shown_for != path_owned {
            // The editor is shared by all images: without this, Ctrl+Z would bring the previous
            // image's memo back into this one.
            forget_undo_history(ctx, edit_id);
            self.memo_shown_for = path_owned.clone();
        }

        egui::Frame::new()
            .fill(BG_SURFACE)
            .corner_radius(CornerRadius::same(8))
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("memo_text_scroll")
                    .min_scrolled_height(inner_h)
                    .max_height(inner_h)
                    .show(ui, |ui| {
                        let note = self.workspace.note_mut(path_owned.as_deref());
                        let out = TextEdit::multiline(note)
                            .id(edit_id)
                            .frame(false)
                            .return_key(return_shortcut)
                            .hint_text(if en {
                                "Write a memo or prompt for this image...\n\nSaved per image automatically.\nCopy puts the full image path on line 1."
                            } else {
                                "この画像のメモ・プロンプトを入力...\n\n画像ごとに自動保存されます。\nコピー時は 1 行目に画像のフルパスが付きます。"
                            })
                            .font(FontId::proportional(13.0))
                            .desired_width(ui.available_width())
                            .min_size(Vec2::new(ui.available_width(), inner_h - 4.0))
                            .show(ui);
                        if out.response.changed() {
                            self.workspace_dirty = true;
                        }
                        // egui-winit hands `ime.rect` (the whole box) to ImmSetCandidateWindow:
                        // use the caret rect so the candidate list appears right under the caret.
                        if out.response.has_focus() {
                            let screen = ctx.screen_rect();
                            ctx.output_mut(|o| {
                                if let Some(ime) = o.ime.as_mut() {
                                    let caret = ime.cursor_rect.expand2(Vec2::new(4.0, 2.0)).intersect(screen);
                                    if caret.width() > 0.0 && caret.height() > 0.0 {
                                        ime.rect = caret;
                                    }
                                }
                            });
                        }
                    });
            });

        if let Some(prompt) = ai_prompt {
            ui.add_space(8.0);
            if centered_text_button(
                ui,
                Vec2::new(ui.available_width(), btn_row_h),
                if en { "Insert embedded AI prompt" } else { "埋め込み AI プロンプトを挿入" },
                12.0,
                ACCENT_UPDATE_BG,
                ACCENT_UPDATE_HOVER,
                ACCENT_UPDATE_FG,
                Stroke::new(1.0_f32, ACCENT_UPDATE_BORDER),
            )
            .on_hover_text(if en { "Append the prompt found in the file metadata" } else { "ファイルのメタデータにあるプロンプトをメモへ追記します" })
            .clicked()
            {
                let note = self.workspace.note_mut(path_owned.as_deref());
                if !note.is_empty() && !note.ends_with('\n') {
                    note.push('\n');
                }
                note.push_str(&prompt);
                self.workspace_dirty = true;
            }
        }

        ui.add_space(gap);
        let total = ui.available_width();
        let copy_w = (total - 96.0 - 8.0).max(120.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if centered_text_button(ui, Vec2::new(copy_w, btn_row_h), if en { "Copy with image path" } else { "画像パス付きでコピー" }, 12.5, ACCENT_WHITE, Color32::WHITE, ICON_ON_WHITE, Stroke::NONE)
                .on_hover_text(if en { "Line 1 = full image path, then your memo" } else { "1 行目に画像のフルパス、続けてメモ本文をコピーします" })
                .clicked()
            {
                let text = self.workspace.note(path_owned.as_deref()).unwrap_or_default().to_string();
                if !text.trim().is_empty() && self.copy_text(&format_note_for_copy(path_owned.as_deref(), &text)) {
                    let msg = self.tr("メモをコピーしました", "Memo copied").to_string();
                    self.show_notice(msg);
                }
            }
            if centered_text_button(ui, Vec2::new(96.0, btn_row_h), if en { "Text only" } else { "本文のみ" }, 12.0, BG_SURFACE, BG_HOVER, TEXT_PRIMARY, Stroke::new(1.0_f32, BORDER_SUBTLE)).clicked() {
                let text = self.workspace.note(path_owned.as_deref()).unwrap_or_default().to_string();
                if !text.trim().is_empty() && self.copy_text(&text) {
                    let msg = self.tr("本文をコピーしました", "Text copied").to_string();
                    self.show_notice(msg);
                }
            }
        });
    }

    fn draw_details_tab(&mut self, ui: &mut egui::Ui) {
        let en = self.is_en();
        let Some(img) = self.current.clone() else {
            ui.label(RichText::new(self.tr("画像が開かれていません", "No image open")).color(TEXT_SECONDARY));
            return;
        };
        let mut copy_req: Option<(String, String)> = None;

        let section = |ui: &mut egui::Ui, title: &str| {
            ui.add_space(6.0);
            menu_section_label(ui, title);
        };
        let row = |ui: &mut egui::Ui, k: &str, v: &str| {
            ui.horizontal_top(|ui| {
                ui.add_sized(
                    Vec2::new(104.0, 18.0),
                    egui::Label::new(RichText::new(k).size(11.5).color(TEXT_DISABLED)),
                );
                ui.add(egui::Label::new(RichText::new(v).size(12.0).color(TEXT_PRIMARY)).wrap().selectable(true));
            });
        };

        ScrollArea::vertical().id_salt("details_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            section(ui, if en { "FILE" } else { "ファイル" });
            row(ui, if en { "Name" } else { "名前" }, &file_name(&img.path));
            if let Some(dir) = img.path.parent() {
                row(ui, if en { "Folder" } else { "フォルダ" }, &dir.to_string_lossy());
            }
            row(ui, if en { "Size" } else { "容量" }, &format!("{} ({} bytes)", human_size(img.file_size), img.file_size));
            if let Ok(md) = std::fs::metadata(&img.path) {
                if let Ok(m) = md.modified() {
                    row(ui, if en { "Modified" } else { "更新日時" }, &format_system_time(m));
                }
            }

            section(ui, if en { "IMAGE" } else { "画像" });
            let mut res = format!("{} × {} px ({:.1} MP)", img.width, img.height, (img.width as f64 * img.height as f64) / 1e6);
            if img.meta.decoder == RAW_PREVIEW {
                res.push_str(if en { "\nEmbedded preview, not the sensor size" } else { "\n埋め込みプレビューの寸法（撮影時の画素数ではありません）" });
            }
            row(ui, if en { "Resolution" } else { "解像度" }, &res);
            row(ui, if en { "Format" } else { "形式" }, img.format.label());
            if let Some(ct) = img.meta.color_type.as_ref() {
                row(ui, if en { "Pixels" } else { "画素形式" }, ct);
            }
            let icc = match (&img.meta.icc_description, img.meta.icc_converted) {
                (Some(d), true) => format!("{d} → sRGB"),
                (Some(d), false) => d.clone(),
                (None, _) => if en { "sRGB (assumed)".into() } else { "sRGB（埋め込みなし）".into() },
            };
            row(ui, if en { "Color profile" } else { "カラープロファイル" }, &icc);
            if img.meta.orientation > 1 {
                row(ui, if en { "EXIF orientation" } else { "EXIF 向き" }, &format!("{} ({})", img.meta.orientation, if en { "auto-corrected" } else { "自動補正済み" }));
            }
            if img.is_animated() {
                let mut v = format!("{} frames · {:.2} s", img.frames.len(), img.meta.anim_duration_ms as f64 / 1000.0);
                if img.truncated_anim {
                    v.push_str(if en { " (truncated: memory cap)" } else { "（メモリ上限で一部のみ）" });
                }
                row(ui, if en { "Animation" } else { "アニメーション" }, &v);
            }
            row(ui, if en { "Decoder" } else { "デコーダー" }, &format!("{} · {:.0} ms", img.meta.decoder, img.decode_ms));
            row(
                ui,
                if en { "Prefetch cache" } else { "先読みキャッシュ" },
                &format!("{} / {}", human_size(self.cache.used_bytes() as u64), human_size(DEFAULT_BUDGET_BYTES as u64)),
            );

            if !img.meta.exif.is_empty() {
                section(ui, if en { "CAMERA (EXIF)" } else { "カメラ情報 (EXIF)" });
                for (k, v) in &img.meta.exif {
                    row(ui, k, v);
                }
            }

            if !img.meta.text_chunks.is_empty() {
                section(ui, if en { "TEXT / AI METADATA" } else { "テキスト / AI 生成情報" });
                for (i, (k, v)) in img.meta.text_chunks.iter().enumerate() {
                    egui::Frame::new()
                        .fill(BG_SURFACE)
                        .corner_radius(CornerRadius::same(8))
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(k).size(12.0).strong().color(ACCENT_UPDATE_FG));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if centered_text_button(ui, Vec2::new(58.0, 24.0), if en { "Copy" } else { "コピー" }, 11.5, BG_DOCK, BG_HOVER, TEXT_PRIMARY, Stroke::new(1.0_f32, BORDER_SUBTLE)).clicked() {
                                        copy_req = Some((k.clone(), v.clone()));
                                    }
                                });
                            });
                            let shown: String = v.chars().take(20_000).collect();
                            let mut ro: &str = shown.as_str();
                            TextEdit::multiline(&mut ro)
                                .id(Id::new(("meta_text_ro", i)))
                                .frame(false)
                                .font(FontId::monospace(11.5))
                                .desired_rows(shown.lines().count().clamp(1, 14))
                                .desired_width(ui.available_width())
                                .show(ui);
                        });
                }
            }
        });

        if let Some((k, v)) = copy_req {
            if self.copy_text(&v) {
                let msg = if en { format!("Copied: {k}") } else { format!("コピー: {k}") };
                self.show_notice(msg);
            }
        }
    }

    // ------------------------------------------------------------------
    // Empty / status states (only when no image is on screen)
    // ------------------------------------------------------------------

    fn draw_status_card(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let en = self.is_en();
        let (title, body, col) = match self.load_error.as_ref() {
            Some(err) => (
                if en { "Could not open this image" } else { "この画像を開けませんでした" },
                err.clone(),
                ACCENT_ERR,
            ),
            None => (if en { "Loading…" } else { "読み込み中…" }, String::new(), TEXT_SECONDARY),
        };
        let p = ui.painter();
        p.text(rect.center() - Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, title, FontId::proportional(15.0), col);
        if !body.is_empty() {
            let short: String = body.chars().take(140).collect();
            p.text(rect.center() + Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, short, FontId::proportional(11.5), TEXT_SECONDARY);
        }
    }

    fn draw_empty_welcome(&mut self, ui: &mut egui::Ui, rect: Rect) {
        let en = self.is_en();
        let card_w = 420.0_f32.min(rect.width() - 32.0);
        let card_h = 280.0_f32.min(rect.height() - 32.0);
        let card = Rect::from_center_size(rect.center(), Vec2::new(card_w, card_h));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(card), |ui| {
            egui::Frame::new()
                .fill(BG_DOCK)
                .corner_radius(CornerRadius::same(12))
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .inner_margin(Margin::same(24))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("RustViewer").size(22.0).strong().color(TEXT_PRIMARY));
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(if en { "Drop an image here" } else { "画像をここにドラッグ＆ドロップ" })
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("PNG · JPEG · WebP · GIF · AVIF · SVG · HEIC · PSD · RAW …")
                                .size(11.0)
                                .color(TEXT_DISABLED),
                        );
                        ui.add_space(18.0);
                        if centered_text_button(ui, Vec2::new(210.0, 36.0), if en { "Open Image" } else { "画像を開く" }, 13.0, ACCENT_WHITE, Color32::WHITE, ICON_ON_WHITE, Stroke::NONE).clicked() {
                            self.open_file_dialog_async();
                        }
                        let recents: Vec<String> = self.workspace.recent_files.iter().take(3).cloned().collect();
                        if !recents.is_empty() {
                            ui.add_space(14.0);
                            menu_divider(ui);
                            ui.add_space(4.0);
                            for path_str in recents {
                                let p = PathBuf::from(&path_str);
                                let label = format!(
                                    "{}   ·   {}",
                                    elide_middle(&file_name(&p), 32),
                                    elide_middle(&parent_folder_name(&p), 16)
                                );
                                if centered_text_button(ui, Vec2::new(card_w - 60.0, 28.0), &label, 12.0, BG_SURFACE, BG_HOVER, TEXT_PRIMARY, Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .on_hover_text(&path_str)
                                    .clicked()
                                {
                                    self.open_image(p);
                                }
                                ui.add_space(4.0);
                            }
                        }
                    });
                });
        });
    }

    fn draw_shortcuts_modal(&mut self, ctx: &Context) {
        if !self.show_shortcuts_modal {
            return;
        }
        let en = self.is_en();
        if draw_modal_backdrop(ctx, "shortcuts_backdrop", true) {
            self.show_shortcuts_modal = false;
            return;
        }
        let mut close_req = false;
        egui::Window::new("rustviewer_shortcuts_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(modal_card_frame())
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if en { "Keyboard Shortcuts" } else { "キーボードショートカット" }).size(15.5).strong().color(TEXT_PRIMARY));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if modal_close_button(ui, true).clicked() {
                            close_req = true;
                        }
                    });
                });
                menu_divider(ui);
                egui::Grid::new("shortcuts_grid").num_columns(2).spacing([22.0, 7.0]).show(ui, |ui| {
                    for (k, ja, enl) in SHORTCUTS {
                        ui.label(RichText::new(*k).monospace().size(12.0).color(TEXT_PRIMARY));
                        ui.label(RichText::new(if en { *enl } else { *ja }).size(12.5).color(TEXT_SECONDARY));
                        ui.end_row();
                    }
                });
            });
        if close_req {
            self.show_shortcuts_modal = false;
        }
    }

    fn draw_update_modal(&mut self, ctx: &Context) {
        if !self.show_update_modal {
            return;
        }
        let Some(rel) = self.available_update.clone() else {
            self.show_update_modal = false;
            return;
        };

        let en = self.is_en();
        let downloading = self.update_downloading;
        if draw_modal_backdrop(ctx, "update_backdrop", !downloading) && !downloading {
            self.show_update_modal = false;
            return;
        }

        let mut trigger_download = false;
        let mut close_clicked = false;

        egui::Window::new("rustviewer_update_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .frame(modal_card_frame())
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing.y = 12.0;

                // --- Custom Header Row ---
                ui.horizontal(|ui| {
                    // Blue update icon badge (28x28)
                    let (badge_rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    let painter = ui.painter();
                    painter.rect_filled(badge_rect, CornerRadius::same(8), ACCENT_UPDATE_BG);
                    painter.rect_stroke(
                        badge_rect,
                        CornerRadius::same(8),
                        Stroke::new(1.0_f32, ACCENT_UPDATE_BORDER),
                        StrokeKind::Inside,
                    );
                    draw_up_arrow_icon(painter, badge_rect.center(), 5.5, ACCENT_UPDATE_FG);

                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new(if en {
                                "Update Available"
                            } else {
                                "RustViewer アップデート"
                            })
                            .size(15.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(if en {
                                "A newer version of RustViewer is ready to install"
                            } else {
                                "新しいバージョンが利用可能です"
                            })
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                        );
                    });

                    ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                        if modal_close_button(ui, !downloading).clicked() {
                            close_clicked = true;
                        }
                    });
                });

                // --- Version Transition Card ---
                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            draw_inline_pill(
                                ui,
                                &format!("v{CURRENT_VERSION}"),
                                BG_DOCK,
                                TEXT_SECONDARY,
                                BORDER_SUBTLE,
                            );
                            ui.label(RichText::new("→").size(12.5).color(TEXT_DISABLED));
                            draw_inline_pill(
                                ui,
                                &rel.tag_name,
                                ACCENT_UPDATE_BG,
                                ACCENT_UPDATE_FG,
                                ACCENT_UPDATE_BORDER,
                            );

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let mut meta_parts = Vec::new();
                                if let Some(sz) = rel.exe_size {
                                    meta_parts.push(format!("{:.1} MB", sz as f64 / (1024.0 * 1024.0)));
                                }
                                if rel.exe_sha256.is_some() {
                                    meta_parts.push("SHA-256 ✓".to_string());
                                }
                                if !meta_parts.is_empty() {
                                    ui.label(
                                        RichText::new(meta_parts.join("  ·  "))
                                            .monospace()
                                            .size(11.0)
                                            .color(TEXT_SECONDARY),
                                    );
                                }
                            });
                        });
                    });

                // --- Cleaned Release Notes Box ---
                let cleaned_notes = clean_release_notes(&rel.body);
                if !cleaned_notes.is_empty() {
                    egui::Frame::new()
                        .fill(BG_CANVAS)
                        .corner_radius(CornerRadius::same(8))
                        .stroke(Stroke::new(1.0_f32, DIVIDER_HAIRLINE))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt("update_release_notes_scroll")
                                .max_height(175.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    for line in &cleaned_notes {
                                        match line {
                                            ReleaseNoteLine::Heading(text) => {
                                                ui.add_space(2.0);
                                                ui.label(
                                                    RichText::new(text)
                                                        .size(12.0)
                                                        .strong()
                                                        .color(TEXT_PRIMARY),
                                                );
                                            }
                                            ReleaseNoteLine::Bullet(text) => {
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.label(
                                                        RichText::new("•")
                                                            .size(12.0)
                                                            .color(ACCENT_UPDATE_FG),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(text)
                                                                .size(12.0)
                                                                .color(TEXT_SECONDARY),
                                                        )
                                                        .wrap(),
                                                    );
                                                });
                                            }
                                            ReleaseNoteLine::Text(text) => {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(text)
                                                            .size(12.0)
                                                            .color(TEXT_SECONDARY),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        }
                                    }
                                });
                        });
                }

                // --- Sleek Custom Progress Bar (when downloading) ---
                if downloading {
                    let (dl, total) = self.update_progress.unwrap_or((0, 0));
                    let frac = if total > 0 {
                        (dl as f32 / total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let status_left = if en {
                        "Downloading update..."
                    } else {
                        "アップデートをダウンロード中..."
                    };
                    let status_right = if total > 0 {
                        format!(
                            "{:.1} / {:.1} MB · {:.0}%",
                            dl as f64 / (1024.0 * 1024.0),
                            total as f64 / (1024.0 * 1024.0),
                            frac * 100.0
                        )
                    } else {
                        format!("{:.1} MB", dl as f64 / (1024.0 * 1024.0))
                    };
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(status_left).size(11.5).color(TEXT_PRIMARY));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(status_right)
                                        .monospace()
                                        .size(11.0)
                                        .color(ACCENT_UPDATE_FG),
                                );
                            });
                        });
                        let (bar_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 6.0),
                            Sense::hover(),
                        );
                        let p = ui.painter();
                        p.rect_filled(bar_rect, CornerRadius::same(3), BG_SURFACE);
                        if frac > 0.005 {
                            let fill_w = (bar_rect.width() * frac).max(6.0);
                            let fill_rect = Rect::from_min_size(
                                bar_rect.min,
                                Vec2::new(fill_w, bar_rect.height()),
                            );
                            p.rect_filled(fill_rect, CornerRadius::same(3), ACCENT_UPDATE_FG);
                        }
                    });
                }

                // --- Error Banner (if any) ---
                if let Some(err) = self.update_error.as_ref() {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(48, 22, 24))
                        .corner_radius(CornerRadius::same(6))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(127, 45, 48)))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(err).size(11.5).color(ACCENT_ERR),
                                )
                                .wrap(),
                            );
                        });
                }

                // --- Unified Footer Action Bar (matched 34px rounded buttons) ---
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let btn_h = 34.0;
                    let rel_btn_w = if en { 118.0 } else { 126.0 };
                    if rounded_action_button(
                        ui,
                        Vec2::new(rel_btn_w, btn_h),
                        if en {
                            "Release Notes ↗"
                        } else {
                            "リリースページ ↗"
                        },
                        12.0,
                        false,
                        BG_SURFACE,
                        BG_HOVER,
                        TEXT_SECONDARY,
                        Stroke::new(1.0_f32, BORDER_SUBTLE),
                        true,
                    )
                    .clicked()
                    {
                        updater::open_url(&rel.html_url);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;

                        if rel.exe_download_url.is_some() {
                            let cta_label = if downloading {
                                if en {
                                    "Installing..."
                                } else {
                                    "更新を適用中..."
                                }
                            } else if en {
                                "Update & Restart"
                            } else {
                                "今すぐ更新して再起動"
                            };
                            let cta_w = if en { 142.0 } else { 164.0 };
                            if rounded_action_button(
                                ui,
                                Vec2::new(cta_w, btn_h),
                                cta_label,
                                12.5,
                                true,
                                if downloading {
                                    BG_SURFACE
                                } else {
                                    ACCENT_UPDATE_FG
                                },
                                if downloading {
                                    BG_SURFACE
                                } else {
                                    ACCENT_UPDATE_FG_HOVER
                                },
                                if downloading {
                                    TEXT_DISABLED
                                } else {
                                    ICON_ON_WHITE
                                },
                                Stroke::NONE,
                                !downloading,
                            )
                            .clicked()
                            {
                                trigger_download = true;
                            }
                        }

                        if !downloading {
                            let later_w = if en { 64.0 } else { 68.0 };
                            if rounded_action_button(
                                ui,
                                Vec2::new(later_w, btn_h),
                                if en { "Later" } else { "あとで" },
                                12.0,
                                false,
                                Color32::TRANSPARENT,
                                BG_HOVER,
                                TEXT_SECONDARY,
                                Stroke::new(1.0_f32, BORDER_SUBTLE),
                                true,
                            )
                            .clicked()
                            {
                                close_clicked = true;
                            }
                        }
                    });
                });

                if rel.exe_download_url.is_none() {
                    ui.label(
                        RichText::new(if en {
                            "This release requires downloading the full ZIP from GitHub Releases."
                        } else {
                            "※ この更新はリリースページから ZIP を取得してください。"
                        })
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                    );
                }
            });

        if trigger_download {
            self.start_update_download(ctx.clone());
        }
        if close_clicked && !downloading {
            self.show_update_modal = false;
        }
    }
}

impl eframe::App for RustViewerApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll_background_events(ctx);
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.workspace.refresh_notes();
        }
        self.was_focused = focused;
        self.reconcile_ime_before_input(ctx);
        self.handle_drag_and_drop(ctx);
        self.handle_keyboard_shortcuts(ctx);
        self.tick_animation(ctx);

        self.draw_bottom_dock(ctx);
        self.draw_right_sidebar(ctx);
        self.draw_canvas(ctx);
        self.draw_shortcuts_modal(ctx);
        self.draw_update_modal(ctx);

        if !self.trace_done && self.trace_first_paint_frame.is_none() {
            trace::stage("first update() done");
        }
        // Opt-in startup trace: the frame AFTER the first textured frame proves it was presented.
        if !self.trace_done {
            let nr = ctx.cumulative_pass_nr();
            match self.trace_first_paint_frame {
                None if self.current_path.is_none()
                    || (self.image_painted
                        && self.current.as_ref().map(|c| &c.path) == self.current_path.as_ref()) =>
                {
                    self.trace_first_paint_frame = Some(nr);
                    ctx.request_repaint();
                }
                Some(first) if nr > first => {
                    self.trace_done = true;
                    if let Some(from) = self.trace_warm_from.take() {
                        let decode = self.current.as_ref().map(|c| c.decode_ms).unwrap_or(0.0);
                        trace::append_line(&format!(
                            "warm_pipe_to_present_ms={:.1} decode_ms={decode:.1}",
                            from.elapsed().as_secs_f64() * 1000.0
                        ));
                        return;
                    }
                    let ms = trace::since_process_start()
                        .map(|d| d.as_secs_f64() * 1000.0)
                        .unwrap_or(-1.0);
                    let decode = self.current.as_ref().map(|c| c.decode_ms).unwrap_or(0.0);
                    let (ws, private) = trace::working_set_bytes().unwrap_or((0, 0));
                    trace::append_line(&format!(
                        "first_image_presented_ms={ms:.1} decode_ms={decode:.1} working_set_mb={:.1} private_mb={:.1}",
                        ws as f64 / 1048576.0,
                        private as f64 / 1048576.0
                    ));
                    if std::env::var_os("RUSTVIEWER_TRACE_EXIT").is_some() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                _ => {}
            }
        }
        // Everything else is event driven: a still image costs 0% CPU while idle.
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(gl), Some(canvas)) = (gl, self.gl_canvas.as_ref()) {
            if let Ok(mut c) = canvas.lock() {
                c.destroy(gl);
            }
        }
        // Also completes a background save that is still running.
        self.workspace.save_sync();
    }
}

// ----------------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------------

/// Resolve any arrow/Home/End keys pressed while the initial folder scan was still running.
/// Returns `Some((target_index, nav_forward))` when the queued keys move away from `start_idx`.
fn resolve_pending_nav(start_idx: usize, len: usize, queue: &[PendingNav]) -> Option<(usize, bool)> {
    if len <= 1 || queue.is_empty() {
        return None;
    }
    let mut idx = start_idx as isize;
    let mut forward = true;
    for &item in queue {
        match item {
            PendingNav::Step(d) => {
                idx = (idx + d).rem_euclid(len as isize);
                forward = d >= 0;
            }
            PendingNav::First => {
                idx = 0;
                forward = false;
            }
            PendingNav::Last => {
                idx = (len - 1) as isize;
                forward = true;
            }
        }
    }
    let target = idx as usize;
    (target != start_idx).then_some((target, forward))
}

const SHORTCUTS: &[(&str, &str, &str)] = &[
    ("← / →", "前 / 次の画像（PageUp / PageDown も可）", "Previous / next image (PageUp / PageDown)"),
    ("Home / End", "フォルダの最初 / 最後の画像", "First / last image in folder"),
    ("Wheel / Ctrl+Wheel", "カーソル位置でズーム（設定で前後切替も可）", "Zoom at cursor (or prev/next, see •••)"),
    ("F / 0 · 1", "全体表示 · 100%（画素等倍）", "Fit · 100% (pixel-exact)"),
    ("+ / -", "ズームイン / アウト", "Zoom in / out"),
    ("Double-click", "全体表示 ↔ 100% 切替", "Toggle Fit ↔ 100%"),
    ("R / Shift+R", "右 / 左に 90° 回転", "Rotate right / left 90°"),
    ("N", "拡大補間 スムーズ ↔ ニアレスト", "Upscale filter Smooth ↔ Nearest"),
    ("T", "透過チェッカー背景", "Transparency checkerboard"),
    ("I", "カラーピッカー（座標・#HEX・RGB 読取 / クリックでコピー）", "Color picker (coords · #HEX · RGB / click to copy)"),
    ("V / Shift+V", "2枚比較（分割 ↔ 並列 ↔ OFF） / 比較元に固定", "Compare 2 images (Split ↔ Side-by-side) / Pin ref"),
    ("Space · , / .", "アニメ再生 / 一時停止 · コマ送り", "Play / pause animation · step frames"),
    ("Ctrl+C", "画像をコピー", "Copy image"),
    ("Ctrl+Shift+C", "フルパスをコピー", "Copy full path"),
    ("Delete", "ゴミ箱へ移動して次の画像へ", "Move to Recycle Bin, show next"),
    ("Tab / Ctrl+P", "サイドバー（メモ / 詳細）を開閉", "Toggle sidebar (memo / details)"),
    ("Ctrl+O", "画像を開く", "Open image"),
];

fn parent_folder_name(p: &Path) -> String {
    p.parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Shorten long names in the middle ("very_long…name.png") so the extension stays visible.
fn elide_middle(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars || max_chars < 5 {
        return s.to_string();
    }
    let keep = max_chars - 1;
    let tail = keep / 2;
    let head = keep - tail;
    let head_s: String = s.chars().take(head).collect();
    let tail_s: String = s.chars().skip(n - tail).collect();
    format!("{head_s}…{tail_s}")
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| p.to_string_lossy().to_string())
}

fn forget_undo_history(ctx: &Context, edit_id: Id) {
    if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, edit_id) {
        state.clear_undoer();
        state.store(ctx, edit_id);
    }
}

/// Memo copy format: full image path on line 1, then the memo.
fn format_note_for_copy(path: Option<&Path>, text: &str) -> String {
    match path {
        Some(p) => format!("{}\n{text}", p.display()),
        None => text.to_string(),
    }
}

/// Pick the most prompt-like text chunk (A1111 `parameters`, ComfyUI `prompt`, EXIF UserComment).
fn ai_prompt_of(img: &DecodedImage) -> Option<String> {
    const KEYS: &[&str] = &["parameters", "prompt", "Description", "UserComment", "Comment"];
    for k in KEYS {
        if let Some((_, v)) = img
            .meta
            .text_chunks
            .iter()
            .find(|(key, v)| key.eq_ignore_ascii_case(k) && !v.trim().is_empty())
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

/// Draw `tex` into `rect` rotated by `rotation` clockwise quarter turns.
fn paint_rotated(painter: &egui::Painter, tex: egui::TextureId, rect: Rect, rotation: u8) {
    let uvs = [
        Pos2::new(0.0, 0.0),
        Pos2::new(1.0, 0.0),
        Pos2::new(1.0, 1.0),
        Pos2::new(0.0, 1.0),
    ];
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    let r = (rotation % 4) as usize;
    let mut mesh = Mesh::with_texture(tex);
    for (i, c) in corners.iter().enumerate() {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: *c,
            uv: uvs[(i + 4 - r) % 4],
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}

fn format_system_time(t: std::time::SystemTime) -> String {
    // Local time via Win32 to avoid a date-time crate.
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        #[derive(Default, Clone, Copy)]
        struct FileTime {
            lo: u32,
            hi: u32,
        }
        #[repr(C)]
        #[derive(Default)]
        struct SystemTime {
            y: u16,
            mo: u16,
            dow: u16,
            d: u16,
            h: u16,
            mi: u16,
            s: u16,
            ms: u16,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn FileTimeToLocalFileTime(src: *const FileTime, dst: *mut FileTime) -> i32;
            fn FileTimeToSystemTime(src: *const FileTime, dst: *mut SystemTime) -> i32;
        }
        if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
            let ticks = d.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
            let ft = FileTime {
                lo: ticks as u32,
                hi: (ticks >> 32) as u32,
            };
            let mut local = FileTime::default();
            let mut st = SystemTime::default();
            unsafe {
                if FileTimeToLocalFileTime(&ft, &mut local) != 0 && FileTimeToSystemTime(&local, &mut st) != 0 {
                    return format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", st.y, st.mo, st.d, st.h, st.mi, st.s);
                }
            }
        }
    }
    format!("{t:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elide_middle_keeps_extension_visible() {
        assert_eq!(elide_middle("short.png", 20), "short.png");
        let e = elide_middle("a_very_long_generated_image_name_0001.png", 16);
        assert_eq!(e.chars().count(), 16);
        assert!(e.ends_with(".png") && e.contains('…'));
    }

    #[test]
    fn memo_copy_puts_full_image_path_on_first_line() {
        let p = Path::new(r"D:\images\sample 01.png");
        assert_eq!(
            format_note_for_copy(Some(p), "1girl, 夕焼け, masterpiece"),
            "D:\\images\\sample 01.png\n1girl, 夕焼け, masterpiece"
        );
        assert_eq!(format_note_for_copy(None, "メモのみ"), "メモのみ");
    }

    #[test]
    fn undo_never_brings_back_the_memo_of_another_image() {
        let ctx = Context::default();
        let id = Id::new("memo");
        let mut time = 0.0;
        let mut frame = |text: &mut String, events: Vec<Event>| {
            time += 0.1;
            let modifiers = if events.iter().any(|e| matches!(e, Event::Key { .. })) {
                Modifiers::CTRL | Modifiers::COMMAND
            } else {
                Modifiers::NONE
            };
            let input = egui::RawInput { time: Some(time), events, modifiers, focused: true, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    TextEdit::multiline(text).id(id).show(ui).response.request_focus();
                });
            });
        };
        let undo = || Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::CTRL | Modifiers::COMMAND,
        };
        let (mut a, mut b) = ("AAA".to_string(), "BBB".to_string());
        (0..30).for_each(|_| frame(&mut a, vec![]));
        frame(&mut a, vec![Event::Text("x".into())]);
        (0..30).for_each(|_| frame(&mut a, vec![]));
        assert_eq!(a, "AAAx");

        forget_undo_history(&ctx, id); // switching to the next image
        (0..30).for_each(|_| frame(&mut b, vec![]));
        frame(&mut b, vec![undo()]);
        assert_eq!(b, "BBB");
        // Undo still works within the new memo.
        frame(&mut b, vec![Event::Text("y".into())]);
        (0..30).for_each(|_| frame(&mut b, vec![]));
        assert_ne!(b, "BBB");
        frame(&mut b, vec![undo()]);
        assert_eq!(b, "BBB");
    }

    #[test]
    fn shortcuts_table_is_complete() {
        assert!(SHORTCUTS.iter().any(|(k, _, _)| k.contains("Ctrl+Shift+C")));
        assert!(SHORTCUTS.iter().any(|(k, _, _)| *k == "I"));
        assert!(SHORTCUTS.iter().any(|(k, _, _)| k.contains("Shift+V")));
        assert!(SHORTCUTS.iter().all(|(k, ja, en)| !k.is_empty() && !ja.is_empty() && !en.is_empty()));
    }

    #[test]
    fn pending_nav_resolves_queued_steps_first_last_and_wrap() {
        // 3 rapid Right presses from index 0 in a 5-file folder -> index 3, forward=true
        assert_eq!(
            resolve_pending_nav(0, 5, &[PendingNav::Step(1), PendingNav::Step(1), PendingNav::Step(1)]),
            Some((3, true))
        );
        // Single Left press from index 0 wraps to last (index 4), forward=false
        assert_eq!(resolve_pending_nav(0, 5, &[PendingNav::Step(-1)]), Some((4, false)));
        // End then Left -> index 3
        assert_eq!(
            resolve_pending_nav(0, 5, &[PendingNav::Last, PendingNav::Step(-1)]),
            Some((3, false))
        );
        // Right then Left returns to start_idx -> None (no redundant reload)
        assert_eq!(
            resolve_pending_nav(2, 5, &[PendingNav::Step(1), PendingNav::Step(-1)]),
            None
        );
        // Single-file folder -> None
        assert_eq!(resolve_pending_nav(0, 1, &[PendingNav::Step(1)]), None);
    }
}
