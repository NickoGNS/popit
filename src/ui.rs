use crate::config::{AppEntry, Config, ConfigFile, FolderName, Slot, Surface};
use crate::layout::{self, Degrees, PhysicalPoint, PhysicalSize};
use crate::session::{
    Blur, Drag, Edited, Editing, FailedIn, FanChildren, Progress, Session, Settle, Toggled, View,
    ease_glows,
};
use crate::target::Target;
use crate::{config, update, win};
use futures::StreamExt;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::{HashMap, hash_map::Entry};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

const MARGIN: f32 = 8.0;
/// How long tiles take to glide to their new cells after a drag swap.
const SLIDE_TIME: Duration = Duration::from_millis(180);
/// Logical pixels a pressed wedge must travel before it lifts.
const DRAG_START: f32 = 6.0;
const BLANK_FRAME_SETTLE: Duration = Duration::from_millis(32);
const BLUR_POLL: Duration = Duration::from_millis(40);
const ICON_PX: i32 = 64;
const ICON_SIZE: f32 = 40.0;
const SYMBOLS: &str = "Segoe MDL2 Assets";

const BG: u32 = 0x0a0a0b;
const LINE: u32 = 0x16161a;
const CHIP: u32 = 0x1c1c22;
const HOVER: u32 = 0x26262e;
const TEXT: u32 = 0xededef;
const TEXT2: u32 = 0xc2c2ca;
const DIM: u32 = 0x9090a0;
const DANGER: u32 = 0xea6a6a;
const BLUE: u32 = 0x3987e5;
const WARN: u32 = 0xfab219;
const GOOD: u32 = 0x2fb45a;
const FOLDER_BG: u32 = 0x0e1623;
const FOLDER_TILE: u32 = 0x202b39;
const BLUE_UNDER: u32 = 0x1b3f6b;
const NEUTRAL: u32 = 0x5b6475;
const LIT_SHADE: f32 = 0.6;
const TILE_GAP: f32 = 3.0;
const RADIUS_SM: f32 = 7.0;
const RADIUS_MD: f32 = 10.0;
const RADIUS_WINDOW: f32 = 16.0;
const CORNER: f32 = 6.0;
const WHEEL_GAP: f32 = 4.5;
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(10);
// A release test run must not rewrite the owner's launch-at-login entry either.
const DEV_BUILD: bool = cfg!(any(debug_assertions, test));

pub enum Signal {
    Toggle,
    Radial,
}

#[derive(Clone, Copy, PartialEq)]
enum CheckTrigger {
    Timer,
    User,
}

pub struct Launcher {
    config: Config,
    file: ConfigFile,
    config_error: Option<String>,
    radial_error: Option<String>,
    login_error: Option<String>,
    session: Session,
    anchor: PhysicalPoint,
    hwnd: HWND,
    focus: FocusHandle,
    icons: HashMap<Target, Icon>,
    icon_colors: HashMap<Target, u32>,
    animate: bool,
    fade_epoch: u64,
    blanked: bool,
    /// gpui has no hover transitions.
    hovered: Option<TileId>,
    glows: HashMap<TileId, Progress>,
    glow_running: bool,
    explorer_menu_open: bool,
    shell: Option<win::ShellMenu>,
    available: Option<update::Release>,
    updating: bool,
    update_note: Option<String>,
    /// Drawer drag: the payload it began with, and the tile as it stands now (it moves live).
    drag: Option<(Slot, Slot)>,
    before_drag: Option<Config>,
    /// Tiles still short of their new cell after a live reorder, as pixels, by (in panel, key).
    slides: HashMap<(bool, String), (f32, f32)>,
    slide_epoch: u64,
    slide_until: Instant,
    _activation: Subscription,
}

type TileId = (&'static str, usize);

enum Icon {
    Loading,
    Ready(Arc<RenderImage>),
}

impl Launcher {
    pub fn new(
        config_path: PathBuf,
        radial_error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() || this.explorer_menu_open {
                return;
            }
            match this.session.blurred(win::left_button_down()) {
                Blur::Hide => this.hide(cx),
                Blur::Defer => this.hide_after_release(window, cx),
                Blur::Ignore => {}
            }
        });
        win::strip_frame(win::hwnd(window));
        let mut this = Self {
            config: Config::default(),
            file: ConfigFile::new(config_path),
            config_error: None,
            radial_error,
            login_error: None,
            session: Session::new(Instant::now()),
            anchor: win::cursor_pos(),
            hwnd: win::hwnd(window),
            focus: cx.focus_handle(),
            icons: HashMap::new(),
            icon_colors: HashMap::new(),
            animate: true,
            fade_epoch: 0,
            blanked: false,
            hovered: None,
            glows: HashMap::new(),
            glow_running: false,
            explorer_menu_open: false,
            shell: None,
            available: None,
            updating: false,
            update_note: None,
            drag: None,
            before_drag: None,
            slides: HashMap::new(),
            slide_epoch: 0,
            slide_until: Instant::now(),
            _activation: activation,
        };
        this.reload(cx);
        this
    }

    pub fn listen(
        &self,
        mut signals: UnboundedReceiver<Signal>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(signal) = signals.next().await {
                let updated = this.update_in(cx, |this, window, cx| match signal {
                    Signal::Toggle => this.toggle(window, cx),
                    Signal::Radial => this.show_radial(window, cx),
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn watch_for_updates(&self, cx: &mut Context<Self>) {
        if !update::ENABLED {
            return;
        }
        update::delete_leftovers_after_a_good_start();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK_AFTER).await;
            loop {
                let alive = this.update(cx, |this, cx| {
                    if this.config.check_updates {
                        this.check_updates(CheckTrigger::Timer, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(update::CHECK_EVERY).await;
            }
        })
        .detach();
    }

    fn check_updates(&mut self, trigger: CheckTrigger, cx: &mut Context<Self>) {
        if !update::ENABLED || self.updating {
            return;
        }
        let prerelease = self.config.prerelease_updates;
        let checking = cx
            .background_executor()
            .spawn(async move { update::check_blocking(prerelease) });
        cx.spawn(async move |this, cx| {
            let found = checking.await;
            this.update(cx, |this, cx| {
                if this.config.prerelease_updates != prerelease {
                    return;
                }
                this.update_note = None;
                match found {
                    Ok(release) => {
                        if trigger == CheckTrigger::User && release.is_none() {
                            this.update_note =
                                Some(format!("Popit v{} · up to date", update::VERSION));
                        }
                        this.available = release;
                    }
                    Err(e) if trigger == CheckTrigger::User => this
                        .session
                        .set_status(format!("Could not check for updates: {e}")),
                    Err(_) => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(release) = self.available.clone().filter(|_| !self.updating) else {
            return;
        };
        self.updating = true;
        cx.notify();
        let installing = cx
            .background_executor()
            .spawn(async move { update::install_blocking(&release) });
        cx.spawn(async move |this, cx| {
            let result = installing.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => cx.quit(),
                Err(e) => {
                    this.updating = false;
                    this.session.set_status(format!("Update failed: {e}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_radial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A drawer drag reloads when it ends below, and says that its order was lost.
        if self.drag.is_none() {
            self.reload_if_stale(cx);
        }
        if self.config_error.is_some() {
            if self.session.is_shown() {
                self.place(cx);
                cx.notify();
            } else {
                self.toggle(window, cx);
            }
            return;
        }
        let cursor = win::cursor_pos();
        let monitor = win::monitor_at(cursor);
        let side = monitor.px_per_logical.physical(layout::RADIAL_SIZE);
        let b = monitor.bounds;
        let origin = PhysicalPoint {
            x: (cursor.x - side / 2).clamp(b.left, (b.right - side).max(b.left)),
            y: (cursor.y - side / 2).clamp(b.top, (b.bottom - side).max(b.top)),
        };
        let center = PhysicalPoint {
            x: origin.x + side / 2,
            y: origin.y + side / 2,
        };
        let was_shown = self.session.is_shown();
        if !self.session.open_radial(center, monitor.px_per_logical) {
            return;
        }
        cx.stop_active_drag(window);
        self.end_drag(None, cx);
        if self.config_error.is_some() {
            self.session.open_drawer();
            self.place(cx);
            return cx.notify();
        }
        self.animate = win::animations_enabled();
        if !self.animate
            && let Some(r) = self.session.radial_mut()
        {
            r.open_progress = Progress::FULL;
        }
        let hwnd = self.hwnd;
        self.blanked = true;
        window.focus(&self.focus, cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            if was_shown {
                cx.background_executor().timer(BLANK_FRAME_SETTLE).await;
            }
            cx.foreground_executor()
                .spawn(async move { win::show_at(hwnd, origin, PhysicalSize { w: side, h: side }) })
                .await;
            this.update(cx, |this, cx| {
                this.blanked = false;
                cx.notify();
            })
            .ok();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let tick = this.update(cx, |this, cx| {
                    this.radial_tick(win::key_down(win::RADIAL_KEY), cx)
                });
                if !matches!(tick, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn radial_tick(&mut self, held: bool, cx: &mut Context<Self>) -> bool {
        if !held && let Some(radial) = self.session.radial() {
            if radial.dragged && self.session.launching().is_none() {
                if self.lifted() {
                    self.radial_release(cx);
                }
                self.hide(cx);
            } else {
                self.finish_radial(cx);
            }
        }
        let slots = self.config.slots(Surface::Radial);
        let Some(radial) = self.session.radial_mut() else {
            return false;
        };
        let folder = |slot: Option<usize>| match slot.and_then(|s| slots.get(s)) {
            Some(Slot::Folder(name)) => Some(name),
            _ => None,
        };
        let dragging = radial.drag.is_some_and(|d| d.lifted);
        let fan = folder(radial.selected)
            .filter(|_| !dragging)
            .map(|name| FanChildren(self.config.members(name).len()));
        let mut moved = radial.point(win::cursor_pos(), slots.len(), fan);
        let open = radial
            .selected
            .filter(|_| folder(radial.selected).is_some() && !dragging);
        moved |= radial.step_fan(open);
        moved |= radial.step_open();
        moved |= radial.step_glow(radial.selected, slots.len(), !self.animate);
        moved |= radial.step_slide(!self.animate);
        moved |= self.drag_radial();
        if moved {
            cx.notify();
        }
        true
    }

    fn lifted(&self) -> bool {
        self.session
            .radial()
            .is_some_and(|r| r.drag.is_some_and(|d| d.lifted))
    }

    /// A press on a wedge starts a possible drag; anywhere else it picks, as before.
    fn radial_press(&mut self, cx: &mut Context<Self>) {
        match self.session.radial_mut() {
            Some(r) if r.fan_child.is_none() && r.selected.is_some() => {
                r.drag = r.selected.map(|from| Drag {
                    from,
                    at: win::cursor_pos(),
                    lifted: false,
                });
                cx.notify();
            }
            _ => self.finish_radial(cx),
        }
    }

    /// Past a few pixels the wedge lifts and follows the cursor; crossing another app or
    /// folder wedge swaps their places while the others slide over. Dropping on a folder
    /// wedge files an app there instead (see `radial_release`).
    fn drag_radial(&mut self) -> bool {
        let cursor = win::cursor_pos();
        let Some(r) = self.session.radial_mut() else {
            return false;
        };
        let Some(mut d) = r.drag else {
            return false;
        };
        if !d.lifted {
            let dist = ((cursor.x - d.at.x) as f32).hypot((cursor.y - d.at.y) as f32);
            if r.px_per_logical.logical_distance(dist) < DRAG_START {
                return false;
            }
            d.lifted = true;
            r.drag = Some(d);
            r.dragged = true;
            self.before_drag.get_or_insert_with(|| self.config.clone());
        }
        let Some(to) = r.selected.filter(|&t| t != d.from) else {
            return true;
        };
        let before = self.config.slots(Surface::Radial);
        let files_into = matches!(
            (before.get(d.from), before.get(to)),
            (Some(Slot::App(i)), Some(Slot::Folder(g))) if !self.config.apps[*i].in_folder(g)
        );
        if files_into || !self.config.reorder_radial(d.from, to) {
            return true;
        }
        let after = self.config.slots(Surface::Radial);
        let n = after.len();
        let Some(r) = self.session.radial_mut() else {
            return true;
        };
        let old = std::mem::take(&mut r.slide);
        r.slide = (0..n)
            .map(|k| {
                let was = before.iter().position(|s| *s == after[k]).unwrap_or(k);
                let gap = layout::wedge_deg(was, n).0 - layout::wedge_deg(k, n).0;
                old.get(was).copied().unwrap_or(0.0) + (gap + 540.0).rem_euclid(360.0) - 180.0
            })
            .collect();
        r.drag = Some(Drag { from: to, ..d });
        true
    }

    /// Mouse up: a press that never lifted is a click; a lifted wedge is dropped where it is.
    fn radial_release(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.session.radial_mut() else {
            return;
        };
        let Some(d) = r.drag.take() else {
            return;
        };
        if !d.lifted {
            self.finish_radial(cx);
            return;
        }
        let slots = self.config.slots(Surface::Radial);
        if let Some(to) = r.selected
            && matches!(
                (slots.get(d.from), slots.get(to)),
                (Some(Slot::App(_)), Some(Slot::Folder(_)))
            )
        {
            let _ = self.config.move_radial(d.from, to);
        }
        self.changed(cx);
    }

    fn finish_radial(&mut self, cx: &mut Context<Self>) {
        let Some(radial) = self.session.radial() else {
            return;
        };
        match self.config.radial_target(radial.selected, radial.fan_child) {
            Some(index) => self.launch(index, cx),
            None => self.hide(cx),
        }
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.session.toggle(Instant::now()) {
            Toggled::Opened => self.show(window, cx),
            Toggled::Closed => self.hide(cx),
            Toggled::BlurClick => {}
        }
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The release of a drag that hiding cut short never reached the hidden window.
        cx.stop_active_drag(window);
        self.reload_if_stale(cx);
        self.anchor = win::cursor_pos();
        self.animate = win::animations_enabled();
        self.fade_epoch += 1;
        self.place(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn status_line(&self) -> Option<(&str, u32)> {
        match self.session.status() {
            Some(s) if self.session.status_is_news() => Some((s, TEXT2)),
            status => status
                .or(self.radial_error.as_deref())
                .or(self.login_error.as_deref())
                .map(|s| (s, DANGER)),
        }
    }

    fn hover(&mut self, id: TileId, over: bool, cx: &mut Context<Self>) {
        if over {
            self.hovered = Some(id);
        } else if self.hovered == Some(id) {
            self.hovered = None;
        }
        if self.glow_running {
            return;
        }
        self.glow_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let running = this.update(cx, |this, cx| {
                    let moved = ease_glows(&mut this.glows, this.hovered, !this.animate);
                    if moved {
                        cx.notify();
                    }
                    this.glow_running = moved;
                    moved
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn hide_after_release(&mut self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLUR_POLL).await;
                let Ok(settle) = this.update_in(cx, |this, window, _| {
                    this.session
                        .settle(win::left_button_down(), window.is_window_active())
                }) else {
                    break;
                };
                match settle {
                    Settle::Wait => {}
                    Settle::Hide => {
                        this.update(cx, |this, cx| this.hide(cx)).ok();
                        break;
                    }
                    Settle::Done => break,
                }
            }
        })
        .detach();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.session.hide(Instant::now());
        self.drag = None;
        self.slides.clear();
        self.reset_hover();
        if self.before_drag.is_some() {
            self.changed(cx);
        }
        cx.notify();
        let hwnd = self.hwnd;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BLANK_FRAME_SETTLE).await;
            if matches!(
                this.update(cx, |this, _| this.session.is_shown()),
                Ok(false)
            ) {
                cx.foreground_executor()
                    .spawn(async move { win::hide(hwnd) })
                    .await;
            }
        })
        .detach();
    }

    fn place(&self, cx: &mut Context<Self>) {
        if !self.session.is_shown() {
            return;
        }
        let view = match self.session.view() {
            View::Settings => layout::SETTINGS_SIZE,
            // The radial sits on the cursor, not at the drawer's anchor.
            View::Radial(_) => return,
            View::Drawer if self.config_error.is_some() => layout::ERROR_SIZE,
            View::Drawer => {
                let open = self
                    .session
                    .open_folder()
                    .map(|f| self.config.members(f).len());
                layout::drawer_size(
                    self.config.slots(Surface::Drawer).len(),
                    self.config.max_columns,
                    open,
                )
            }
        };
        let view = match self.session.actions_for() {
            Some(_) => layout::actions_size(view),
            None => view,
        };
        let monitor = win::monitor_at(self.anchor);
        let px_per_logical = monitor.px_per_logical;
        let room = layout::room(monitor.work, px_per_logical, MARGIN);
        let size = PhysicalSize {
            w: px_per_logical.physical(view.w.min(room.w)),
            h: px_per_logical.physical(view.h.min(room.h)),
        };
        let origin = layout::place(
            self.anchor,
            monitor.bounds,
            monitor.work,
            size,
            px_per_logical.physical(MARGIN),
        );
        let hwnd = self.hwnd;
        cx.foreground_executor()
            .spawn(async move { win::show_at(hwnd, origin, size) })
            .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        match self.file.load() {
            Ok(config) => {
                self.config = config;
                self.config_error = None;
                self.session.edited();
                self.drag = None;
                self.before_drag = None;
                let listed = |t: &Target| self.config.apps.iter().any(|a| &a.target == t);
                self.icons.retain(|t, _| listed(t));
                self.icon_colors.retain(|t, _| listed(t));
                self.load_icons(cx);
                self.forget_missing_folder();
                if !DEV_BUILD {
                    self.set_login(self.config.launch_at_login);
                }
            }
            Err(e) => {
                self.config_error = Some(e);
                self.session.show_error_panel();
            }
        }
    }

    fn reload_if_stale(&mut self, cx: &mut Context<Self>) -> bool {
        let stale = self.file.stale();
        if stale {
            self.reload(cx);
        }
        stale
    }

    fn set_login(&mut self, on: bool) -> bool {
        match win::set_launch_at_login(on) {
            Ok(()) => {
                self.config.launch_at_login = on;
                self.login_error = None;
                true
            }
            Err(e) => {
                self.session.set_status(e.clone());
                self.login_error = Some(e);
                false
            }
        }
    }

    fn toggle_login(&mut self, cx: &mut Context<Self>) {
        if self.config_blocks_edit(cx) {
            return;
        }
        if self.set_login(!self.config.launch_at_login) {
            self.changed(cx);
        } else {
            cx.notify();
        }
    }

    fn config_blocks_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let stale = self.reload_if_stale(cx);
        if !stale && self.config_error.is_none() {
            return false;
        }
        if stale && self.config_error.is_none() {
            self.session
                .set_lost_edit("Config reloaded: repeat your edit".into());
        }
        self.place(cx);
        cx.notify();
        true
    }

    fn changed(&mut self, cx: &mut Context<Self>) -> bool {
        self.before_drag = None;
        self.session.edited();
        self.reset_hover();
        if self.config_blocks_edit(cx) {
            return false;
        }
        let result = self.file.save(&self.config);
        let saved = result.is_ok();
        self.session.saved(result);
        self.forget_missing_folder();
        self.load_icons(cx);
        self.place(cx);
        cx.notify();
        saved
    }

    fn forget_missing_folder(&mut self) {
        let config = &self.config;
        self.session
            .forget_missing_folder(|f| !config.members(f).is_empty());
    }

    fn load_icons(&mut self, cx: &mut Context<Self>) {
        for app in &self.config.apps {
            let Entry::Vacant(slot) = self.icons.entry(app.target.clone()) else {
                continue;
            };
            slot.insert(Icon::Loading);
            let target = app.target.clone();
            let loading = cx.background_executor().spawn({
                let target = target.clone();
                async move { shell_icon_blocking(&target) }
            });
            cx.spawn(async move |this, cx| {
                let (icon, color) = loading.await;
                this.update(cx, |this, cx| {
                    match icon {
                        Some(image) => this.icons.insert(target.clone(), Icon::Ready(image)),
                        None => this.icons.remove(&target),
                    };
                    this.icon_colors.extend(color.map(|c| (target, c)));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    fn launch(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(app) = self.config.apps.get(index) else {
            return;
        };
        if !self.session.try_begin_launch(index) {
            return;
        }
        let (target, args) = (app.target.clone(), app.args.clone());
        let launching = cx
            .background_executor()
            .spawn(async move { win::launch(&target, args.as_deref()) });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = launching.await;
            this.update(cx, |this, cx| {
                // Hiding cleared it: the popup closed or reopened since, so leave it be.
                if this.session.launching() != Some(index) {
                    if let Err(e) = result {
                        this.session.set_status(e);
                        cx.notify();
                    }
                    return;
                }
                match result {
                    // Hide only after the launch returns, so the new app can take the foreground from us.
                    Ok(()) => {
                        this.session.end_launch();
                        this.hide(cx);
                    }
                    Err(e) => {
                        if this.lifted() {
                            this.radial_release(cx);
                        }
                        if this.session.fail_launch(e) == FailedIn::Radial {
                            this.anchor = win::cursor_pos();
                            this.place(cx);
                        }
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn add_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if self
            .config
            .add_apps(paths.iter().map(|p| AppEntry::from_path(p)))
        {
            self.changed(cx);
        }
    }

    fn import_pins(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = config::pins_dir() else {
            self.session
                .set_status("No taskbar pins folder found".into());
            return cx.notify();
        };
        self.import_pins_from(&dir, cx);
    }

    fn import_pins_from(&mut self, dir: &std::path::Path, cx: &mut Context<Self>) {
        let pins = match config::scan_pins(dir) {
            Ok(pins) => pins,
            Err(e) => {
                self.session.set_status(e);
                return cx.notify();
            }
        };
        let added = self
            .config
            .import_pins(&pins, |p| win::shortcut_target(&p.to_string_lossy()));
        // Pins from an import that could not save are not new, so the save is tried again here.
        let in_file = added == 0 && !self.file.behind();
        if in_file || self.changed(cx) {
            self.session.set_news(match added {
                0 => "No new taskbar pins".into(),
                1 => "Added 1 taskbar pin".into(),
                n => format!("Added {n} taskbar pins"),
            });
        }
        cx.notify();
    }

    fn open_actions(&mut self, index: usize, cx: &mut Context<Self>) {
        self.session.open_actions(index);
        self.reset_hover();
        self.prepare_shell(index);
        self.place(cx);
        cx.notify();
    }

    fn close_actions(&mut self, cx: &mut Context<Self>) {
        if self.session.close_actions() {
            self.reset_hover();
            self.place(cx);
            cx.notify();
        }
    }

    fn reset_hover(&mut self) {
        self.hovered = None;
        self.glows.clear();
        self.shell = None;
    }

    fn prepare_shell(&mut self, index: usize) {
        self.shell = self
            .config
            .apps
            .get(index)
            .filter(|a| !matches!(a.target, Target::Url(_)))
            .map(|a| win::ShellMenu::prepare(&a.target));
    }

    fn start_rename(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(app) = self.config.apps.get(index) {
            self.session
                .start_edit(index, Edited::App, app.name.clone());
            self.reset_hover();
            self.place(cx);
            cx.notify();
        }
    }

    fn start_folder_edit(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(app) = self.config.apps.get(index) {
            let current = app
                .folder
                .as_ref()
                .map_or("", FolderName::as_str)
                .to_string();
            self.session.start_edit(index, Edited::Folder, current);
            self.reset_hover();
            self.place(cx);
            cx.notify();
        }
    }

    fn reveal(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(app) = self.config.apps.get(index) else {
            return;
        };
        match win::reveal(&app.target) {
            Ok(()) => self.hide(cx),
            Err(e) => {
                self.session.close_actions();
                self.session.set_status(e);
                self.place(cx);
                cx.notify();
            }
        }
    }

    fn shell_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.take() else {
            return;
        };
        let (tx, rx) = futures::channel::oneshot::channel();
        self.explorer_menu_open = true;
        shell.show(win::cursor_pos(), move |result| {
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await.unwrap_or(Ok(win::MenuOutcome::Dismissed));
            this.update(cx, |this, cx| {
                this.explorer_menu_open = false;
                match result {
                    Ok(win::MenuOutcome::Picked) => this.hide(cx),
                    Ok(win::MenuOutcome::Dismissed) => {
                        win::focus(this.hwnd);
                        if this.session.actions_for() == Some(index) {
                            this.prepare_shell(index);
                        }
                    }
                    Err(e) => {
                        this.session.close_actions();
                        this.session.set_status(e);
                        this.place(cx);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn open_slot(&mut self, n: usize, cx: &mut Context<Self>) {
        match self.config.slots(Surface::Drawer).get(n) {
            Some(Slot::App(i)) => self.launch(*i, cx),
            Some(Slot::Folder(name)) => self.toggle_folder(&name.clone(), cx),
            None => {}
        }
    }

    fn toggle_folder(&mut self, name: &str, cx: &mut Context<Self>) {
        self.session.toggle_folder(name);
        self.place(cx);
        cx.notify();
    }

    fn toggle_folder_pin(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.config.toggle_folder_pin(name) {
            if self.changed(cx) {
                self.session.set_news(if self.config.folder_pinned(name) {
                    format!("{name} pinned to the radial")
                } else {
                    format!("{name} unpinned from the radial")
                });
            }
        } else {
            self.session.set_status(format!(
                "Radial full ({} wedges): unpin one first",
                layout::max_wedges()
            ));
        }
        cx.notify();
    }

    /// The dragged tile crossed another: swap their places now, and slide the tiles over.
    fn drag_over_slot(&mut self, payload: Slot, onto: &Slot, cx: &mut Context<Self>) {
        if self.drag.as_ref().is_none_or(|(p, _)| *p != payload) {
            self.drag = Some((payload.clone(), payload));
        }
        let Some((origin, cur)) = self.drag.clone() else {
            return;
        };
        let files_into = matches!((&cur, onto), (Slot::App(_), Slot::Folder(_)));
        // The tiles still gliding would read as the target and swap straight back.
        if cur == *onto || files_into || Instant::now() < self.slide_until {
            return;
        }
        let before = self.cells();
        let was = self.config.clone();
        if !self.config.move_slot(&cur, onto) {
            return;
        }
        self.before_drag.get_or_insert(was);
        self.session.edited();
        let now = match (&cur, onto) {
            (Slot::App(_), Slot::App(j)) => Slot::App(*j),
            _ => cur,
        };
        self.drag = Some((origin, now));
        self.forget_missing_folder();
        let (cw, ch) = (layout::CELL_W, layout::CELL_H);
        self.slides = self
            .cells()
            .into_iter()
            .filter_map(|(key, (c, r))| {
                let &(oc, or) = before.get(&key)?;
                ((oc, or) != (c, r)).then_some({
                    (
                        key,
                        ((oc as f32 - c as f32) * cw, (or as f32 - r as f32) * ch),
                    )
                })
            })
            .collect();
        self.slide_epoch += 1;
        if self.animate {
            self.slide_until = Instant::now() + SLIDE_TIME;
        }
        self.place(cx);
        cx.notify();
    }

    /// Where each drawer tile sits (column, row), per grid, by what the tile is.
    fn cells(&self) -> HashMap<(bool, String), (usize, usize)> {
        let slots = self.config.slots(Surface::Drawer);
        let (cols, _) = layout::grid(slots.len(), self.config.max_columns);
        let cols = cols.max(1);
        let mut out: HashMap<_, _> = slots
            .iter()
            .enumerate()
            .map(|(k, s)| ((false, self.config.slot_key(s)), (k % cols, k / cols)))
            .collect();
        if let Some(folder) = self.session.open_folder() {
            for (k, i) in self.config.members(folder).into_iter().enumerate() {
                let key = self.config.slot_key(&Slot::App(i));
                out.insert((true, key), (k % cols, k / cols));
            }
        }
        out
    }

    /// Mouse up after a drag: drop on a folder files the app there, then save the order.
    fn end_drag(&mut self, onto: Option<&Slot>, cx: &mut Context<Self>) {
        let Some((_, cur)) = self.drag.take() else {
            return;
        };
        self.slides.clear();
        if let Some(onto) = onto
            && matches!((&cur, onto), (Slot::App(_), Slot::Folder(_)))
        {
            let _ = self.config.move_slot(&cur, onto);
        }
        self.changed(cx);
    }

    fn undo_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let held = cx.stop_active_drag(window) || self.lifted();
        if held {
            if let Some(was) = self.before_drag.take() {
                self.config = was;
            }
            self.drag = None;
            self.slides.clear();
            if let Some(r) = self.session.radial_mut() {
                r.drag = None;
                r.slide.clear();
            }
            self.place(cx);
            cx.notify();
        }
        held
    }

    /// Wraps a tile that is still gliding to its new cell.
    fn sliding(&self, tile: AnyElement, in_panel: bool, key: String) -> AnyElement {
        let Some(&(dx, dy)) = self.slides.get(&(in_panel, key.clone())) else {
            return tile;
        };
        div()
            .relative()
            .w(px(layout::CELL_W))
            .h(px(layout::CELL_H))
            .flex_none()
            .child(tile)
            .with_animation(
                ElementId::Name(format!("slide-{}-{in_panel}-{key}", self.slide_epoch).into()),
                Animation::new(SLIDE_TIME).with_easing(ease_out),
                move |el, d| el.left(px(dx * (1.0 - d))).top(px(dy * (1.0 - d))),
            )
            .into_any_element()
    }

    /// Drag an app or folder tile: it dims where it was while the others make room,
    /// and dropping an app on a folder tile files it there.
    fn draggable(
        &self,
        tile: Stateful<Div>,
        slot: Slot,
        label: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (over, drop_on) = (slot.clone(), slot.clone());
        let held = self.drag.as_ref().is_some_and(|(_, cur)| *cur == slot);
        let folder = matches!(slot, Slot::Folder(_));
        tile.on_drag(slot, move |_, _, _, cx| {
            cx.new(|_| DragGhost(label.clone()))
        })
        .when(held, |t| t.opacity(0.3))
        .when(folder, |t| {
            t.drag_over::<Slot>(|s, _, _, _| s.border_2().border_color(rgb(BLUE)))
        })
        .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<Slot>, _, cx| {
            if e.bounds.contains(&e.event.position) {
                this.drag_over_slot(e.drag(cx).clone(), &over, cx);
            }
        }))
        .on_drop(cx.listener(move |this, _: &Slot, _, cx| this.end_drag(Some(&drop_on), cx)))
    }

    fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.config.toggle_pin(index) {
            self.changed(cx);
        } else if index < self.config.apps.len() {
            self.session.set_status(format!(
                "Radial full ({} wedges): unpin one first",
                layout::max_wedges()
            ));
            self.session.close_actions();
            self.place(cx);
            cx.notify();
        }
    }

    /// gpui ships no text input.
    fn edit_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => {
                self.session.end_edit();
            }
            "enter" => {
                if let Some(Editing { index, text, what }) = self.session.end_edit()
                    && match what {
                        Edited::Folder => self.config.set_folder(index, &text),
                        Edited::App => self.config.rename_app(index, &text),
                    }
                {
                    self.changed(cx);
                }
            }
            "backspace" => {
                if let Some(edit) = self.session.editing_mut() {
                    edit.text.pop();
                }
            }
            "v" if k.modifiers.control => {
                if let (Some(edit), Some(paste)) = (
                    self.session.editing_mut(),
                    cx.read_from_clipboard().and_then(|c| c.text()),
                ) {
                    edit.text.extend(paste.chars().filter(|c| !c.is_control()));
                }
            }
            _ if !k.modifiers.control && !k.modifiers.alt => {
                if let (Some(edit), Some(typed)) = (self.session.editing_mut(), &k.key_char) {
                    edit.text.extend(typed.chars().filter(|c| !c.is_control()));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.session.toggle_settings();
        self.place(cx);
        cx.notify();
    }

    fn edit_border(&self, index: usize) -> Rgba {
        match self.session.editing() {
            Some(edit) if edit.index == index => rgb(WARN),
            _ => rgba(0),
        }
    }

    fn color_of(&self, app: &AppEntry) -> u32 {
        self.icon_colors
            .get(&app.target)
            .copied()
            .unwrap_or(NEUTRAL)
    }

    fn icon(&self, target: &Target, size: f32) -> AnyElement {
        match self.icons.get(target) {
            Some(Icon::Ready(image)) => img(image.clone()).size(px(size)).into_any_element(),
            Some(Icon::Loading) | None => div()
                .size(px(size))
                .rounded(px(size / 4.0))
                .bg(rgb(HOVER))
                .into_any_element(),
        }
    }

    fn render_drawer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(error) = self.config_error.clone() {
            return v_flex()
                .flex_1()
                .min_h_0()
                .p(px(layout::PADDING))
                .gap_2()
                .child(
                    div()
                        .id("error")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .text_color(rgb(DANGER))
                        .text_xs()
                        .child(error),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(button("reload", "Reload").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.reload(cx);
                                this.place(cx);
                                cx.notify();
                            },
                        )))
                        .child(open_config_button(cx))
                        .child(button("quit", "Quit Popit").on_click(|_, _, cx| cx.quit())),
                )
                .into_any_element();
        }
        if self.config.apps.is_empty() {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px_4()
                .text_sm()
                .text_color(rgb(DIM))
                .text_center()
                .child("No apps yet. Open settings to add some.")
                .into_any_element();
        }
        let slots = self.config.slots(Surface::Drawer);
        let (cols, _) = layout::grid(slots.len(), self.config.max_columns);
        let open = self.session.open_folder().map(str::to_string);
        let editing = self.session.editing().map(|e| e.index);
        let mut rows = v_flex().w(px(cols as f32 * layout::CELL_W + 2.0 * layout::PADDING));
        for (r, chunk) in slots.chunks(cols).enumerate() {
            let cells: Vec<AnyElement> = chunk
                .iter()
                .enumerate()
                .map(|(c, slot)| self.slot_cell(r * cols + c, slot, open.as_deref(), editing, cx))
                .collect();
            rows = rows.child(div().px(px(layout::PADDING)).flex().children(cells));
            if let Some(name) = open.as_deref()
                && chunk
                    .iter()
                    .any(|s| matches!(s, Slot::Folder(n) if n == name))
            {
                rows = rows.child(self.folder_panel(name, cols, editing, cx));
            }
        }
        div()
            .id("grid")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(rows)
            .into_any_element()
    }

    fn glow(&self, id: TileId) -> f32 {
        self.glows.get(&id).copied().unwrap_or(Progress::ZERO).get()
    }

    fn render_actions(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let app = &self.config.apps[i];
        let locatable = matches!(app.target, Target::Path(_));
        let row = |k: usize, glyph: char, label: &'static str, hint: Option<String>, on: bool| {
            let id: TileId = ("action", k);
            let g = if on { self.glow(id) } else { 0.0 };
            h_flex()
                .id(id)
                .h(px(layout::ACTION_ROW_H))
                .flex_none()
                .px_3()
                .gap_3()
                .rounded(px(RADIUS_SM))
                .bg(rgb(mix(BG, HOVER, g)))
                .text_sm()
                .when(on, |r| {
                    r.cursor_pointer()
                        .on_hover(cx.listener(move |this, over, _, cx| this.hover(id, *over, cx)))
                })
                .when(!on, |r| r.opacity(0.4))
                .child(
                    div()
                        .w(px(18.0))
                        .font_family(SYMBOLS)
                        .text_size(px(14.0))
                        .text_color(rgb(mix(DIM, TEXT, g)))
                        .child(glyph.to_string()),
                )
                .child(div().flex_1().child(label))
                .children(hint.map(|h| {
                    div()
                        .text_xs()
                        .text_color(rgb(DIM))
                        .max_w(px(90.0))
                        .truncate()
                        .child(h)
                }))
        };
        let pin = if app.pinned {
            "Unpin from radial"
        } else {
            "Pin to radial"
        };
        v_flex()
            .flex_1()
            .px(px(layout::PADDING))
            .pt(px(layout::PADDING / 2.0))
            .pb(px(layout::PADDING))
            .child(
                row(0, '\u{E70F}', "Rename", None, true)
                    .on_click(cx.listener(move |this, _, _, cx| this.start_rename(i, cx))),
            )
            .child(
                row(
                    1,
                    '\u{E8B7}',
                    "Folder\u{2026}",
                    app.folder.as_ref().map(|f| f.as_str().to_string()),
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.start_folder_edit(i, cx))),
            )
            .child(
                row(2, '\u{E718}', pin, None, true)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_pin(i, cx))),
            )
            .child(
                row(3, '\u{E838}', "Open file location", None, locatable).when(locatable, |r| {
                    r.on_click(cx.listener(move |this, _, _, cx| this.reveal(i, cx)))
                }),
            )
            .child(div().h(px(1.0)).mx_3().my(px(3.0)).bg(rgb(LINE)))
            .child(
                row(
                    4,
                    '\u{E712}',
                    "More options",
                    Some("Windows menu".to_string()),
                    !matches!(app.target, Target::Url(_)),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.shell_menu(i, cx))),
            )
            .into_any_element()
    }

    fn slot_cell(
        &self,
        index: usize,
        slot: &Slot,
        open: Option<&str>,
        editing: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tile = match slot {
            Slot::App(i) => self.app_tile(("app", *i), *i, CHIP, editing, cx),
            Slot::Folder(name) => {
                let members = self.config.members(name);
                let target = name.clone();
                let id = ("folder", index);
                let glow = if open == Some(name.as_str()) {
                    1.0
                } else {
                    self.glow(id)
                };
                let pin_target = name.clone();
                cell(
                    self.draggable(
                        tile(
                            id,
                            self.folder_glyph(&members, ICON_SIZE).into_any_element(),
                            name.clone(),
                            BLUE,
                            FOLDER_TILE,
                            glow,
                        )
                        .on_hover(cx.listener(move |this, over, _, cx| this.hover(id, *over, cx)))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.toggle_folder(&target, cx)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_folder_pin(&pin_target, cx)
                            }),
                        ),
                        Slot::Folder(name.clone()),
                        name.clone(),
                        cx,
                    ),
                )
            }
        };
        let key = self.config.slot_key(slot);
        self.sliding(self.entering(tile, index), false, key)
    }

    /// A new opening is a new id, so it plays again; hovering re-renders without replaying it.
    fn entering(&self, tile: AnyElement, index: usize) -> AnyElement {
        if !self.animate {
            return tile;
        }
        let waits = Animation::new(Duration::from_millis((index.min(8) as u64 * 40).max(1)));
        let rises = Animation::new(Duration::from_millis(220)).with_easing(ease_out);
        div()
            .w(px(layout::CELL_W))
            .h(px(layout::CELL_H))
            .flex_none()
            .relative()
            .child(tile)
            .with_animations(
                SharedString::from(format!("enter-{}-{index}", self.fade_epoch)),
                vec![waits, rises],
                |el, step, d| match step {
                    0 => el.opacity(0.0).top(px(6.0)),
                    _ => el.opacity(d).top(px(6.0 * (1.0 - d))),
                },
            )
            .into_any_element()
    }

    fn app_tile(
        &self,
        id: TileId,
        i: usize,
        base: u32,
        editing: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let app = &self.config.apps[i];
        let tile = cell(
            self.draggable(
                tile(
                    id,
                    self.icon(&app.target, ICON_SIZE),
                    app.name.clone(),
                    self.color_of(app),
                    base,
                    self.glow(id),
                )
                .when(editing == Some(i), |d| d.border_2().border_color(rgb(WARN)))
                .on_hover(cx.listener(move |this, over, _, cx| this.hover(id, *over, cx)))
                .on_click(cx.listener(move |this, _, _, cx| this.launch(i, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| this.open_actions(i, cx)),
                ),
                Slot::App(i),
                app.name.clone(),
                cx,
            ),
        );
        if self.session.launching() != Some(i) {
            return tile;
        }
        let loading = div().child(tile);
        if self.animate {
            loading
                .with_animation(
                    ("launching", i),
                    Animation::new(Duration::from_millis(1200))
                        .repeat()
                        .with_easing(pulsating_between(0.4, 0.8)),
                    |el, d| el.opacity(d),
                )
                .into_any_element()
        } else {
            loading.opacity(0.5).into_any_element()
        }
    }

    fn folder_panel(
        &self,
        name: &str,
        cols: usize,
        editing: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cells: Vec<AnyElement> = self
            .config
            .members(name)
            .into_iter()
            .map(|i| {
                let tile = self.app_tile(("member", i), i, CHIP, editing, cx);
                self.sliding(tile, true, self.config.slot_key(&Slot::App(i)))
            })
            .collect();
        div()
            .px(px(layout::PADDING - layout::PANEL_PAD))
            .child(
                div()
                    .w(px(cols as f32 * layout::CELL_W + 2.0 * layout::PANEL_PAD))
                    .p(px(layout::PANEL_PAD))
                    .flex()
                    .flex_wrap()
                    .rounded(px(RADIUS_MD + 4.0))
                    .bg(rgb(FOLDER_BG))
                    .children(cells),
            )
            .with_animation(
                ElementId::Name(format!("panel-{name}").into()),
                Animation::new(Duration::from_millis(if self.animate { 160 } else { 1 }))
                    .with_easing(ease_out),
                |el, d| el.opacity(d),
            )
            .into_any_element()
    }

    fn folder_glyph(&self, members: &[usize], size: f32) -> Div {
        let mini = (size - 10.0) / 2.0;
        div()
            .size(px(size))
            .p(px(4.0))
            .flex()
            .flex_wrap()
            .gap(px(2.0))
            .rounded(px(size / 4.0))
            .bg(rgb(HOVER))
            .children(
                members
                    .iter()
                    .take(4)
                    .map(|&i| self.icon(&self.config.apps[i].target, mini)),
            )
    }

    fn render_radial(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(radial) = self.session.radial() else {
            return div().size_full().into_any_element();
        };
        let (selected, fan_child, fan_folder) =
            (radial.selected, radial.fan_child, radial.fan_folder);
        let lifted = radial.drag.filter(|d| d.lifted).map(|d| d.from);
        let slide = radial.slide.clone();
        let pointer = {
            let c = win::cursor_pos();
            let to = |d: i32| radial.px_per_logical.logical_distance(d as f32);
            (to(c.x - radial.center.x), to(c.y - radial.center.y))
        };
        let t = 1.0 - (1.0 - radial.fan_progress.get()).powi(3);
        let appear = 1.0 - (1.0 - radial.open_progress.get()).powi(3);
        let grow = 0.8 + 0.2 * appear;
        let glow = radial.glow.clone();
        let slots = self.config.slots(Surface::Radial);
        let n = slots.len();
        let (full, half) = (layout::RADIAL_SIZE, layout::RADIAL_SIZE / 2.0);
        let (edge, hub) = (layout::WHEEL_RADIUS * grow, layout::HUB_RADIUS * grow);
        let mut wedges: Vec<Wedge> = Vec::new();
        let mut marks: Vec<AnyElement> = Vec::new();
        let mut label: Option<(String, Option<String>)> = None;
        let place_at = |deg: Degrees, r: f32, size: f32, child: AnyElement| {
            let (sin, cos) = deg.0.to_radians().sin_cos();
            div()
                .absolute()
                .left(px(half + r * sin - size / 2.0))
                .top(px(half - r * cos - size / 2.0))
                .size(px(size))
                .flex()
                .items_center()
                .justify_center()
                .opacity(appear)
                .child(child)
                .into_any_element()
        };
        for (k, slot) in slots.iter().enumerate() {
            let mid = Degrees(layout::wedge_deg(k, n).0 + slide.get(k).copied().unwrap_or(0.0));
            let dragged = lifted == Some(k);
            let half_span = if n == 1 {
                180.0
            } else {
                180.0 / n as f32 - WHEEL_GAP / 2.0
            };
            let on = selected == Some(k);
            let g = glow.get(k).copied().unwrap_or(Progress::ZERO).get();
            let ((lit, under), glyph) = match slot {
                Slot::App(i) => {
                    let app = &self.config.apps[*i];
                    let color = shade(self.color_of(app), LIT_SHADE);
                    let hues = (color, shade(color, 0.55));
                    if on {
                        label = Some((app.name.clone(), None));
                        (hues, self.icon(&app.target, ICON_SIZE))
                    } else {
                        (hues, self.icon(&app.target, 34.0))
                    }
                }
                Slot::Folder(name) => {
                    let glyph = self.folder_glyph(&self.config.members(name), 36.0);
                    if on {
                        label = Some((name.clone(), None));
                    }
                    ((BLUE, BLUE_UNDER), glyph.into_any_element())
                }
            };
            let shift = 4.0 * g;
            let (sin, cos) = mid.0.to_radians().sin_cos();
            if g > 0.0 {
                wedges.push(Wedge::new(
                    hub,
                    edge,
                    mid,
                    half_span,
                    under,
                    appear * g,
                    (shift * sin, -shift * cos + 3.0 * g),
                ));
            }
            wedges.push(Wedge::new(
                hub,
                edge,
                mid,
                half_span,
                mix(CHIP, lit, g),
                if dragged { appear * 0.3 } else { appear },
                (shift * sin, -shift * cos),
            ));
            if dragged {
                // Its place stays open as a ghost while the lifted icon follows the cursor.
                let size = layout::WEDGE_ICON + 8.0;
                marks.push(
                    div()
                        .absolute()
                        .left(px(half + pointer.0 - size / 2.0))
                        .top(px(half + pointer.1 - size / 2.0))
                        .size(px(size))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph)
                        .into_any_element(),
                );
            } else {
                marks.push(place_at(
                    mid,
                    layout::RADIAL_RING * grow + shift,
                    layout::WEDGE_ICON,
                    glyph,
                ));
            }
        }
        if let Some(Slot::Folder(name)) = fan_folder.and_then(|s| slots.get(s))
            && t > 0.0
        {
            let members = self.config.members(name);
            let m = members.len();
            let base = layout::wedge_deg(fan_folder.unwrap_or(0), n);
            let span = layout::fan_step_deg(m);
            let (r0, r1) = (edge + 8.0, edge + layout::FAN_GAP + layout::FAN_DEPTH * t);
            let alpha = (t * 1.6).min(1.0);
            for (j, &i) in members.iter().enumerate() {
                let app = &self.config.apps[i];
                let on = selected == fan_folder && fan_child == Some(j);
                let deg = Degrees(
                    base.0 + (j as f32 - (m as f32 - 1.0) / 2.0) * span.0 * (0.3 + 0.7 * t),
                );
                let half_span = (span.0 / 2.0 - 1.3) * (0.55 + 0.45 * t);
                let lift = if on { 7.0 } else { 0.0 };
                let (sin, cos) = deg.0.to_radians().sin_cos();
                let lit = shade(self.color_of(app), LIT_SHADE);
                if on {
                    wedges.push(Wedge::new(
                        r0,
                        r1,
                        deg,
                        half_span,
                        shade(lit, 0.55),
                        alpha,
                        (lift * sin, -lift * cos + 3.0),
                    ));
                }
                let color = if on { lit } else { FOLDER_TILE };
                wedges.push(Wedge::new(
                    r0,
                    r1,
                    deg,
                    half_span,
                    color,
                    alpha,
                    (lift * sin, -lift * cos),
                ));
                if t > 0.25 {
                    let size = (if on { 32.0 } else { 26.0 }) * (t * 1.2).min(1.0);
                    let glyph = self.icon(&app.target, size);
                    marks.push(place_at(deg, (r0 + r1) / 2.0 + lift, size + 8.0, glyph));
                }
                if on {
                    label = Some((app.name.clone(), Some(name.clone())));
                }
            }
        }
        if let Some(app) = self
            .session
            .launching()
            .and_then(|i| self.config.apps.get(i))
        {
            label = Some((format!("Opening {}…", app.name), None));
        }
        if let Some(slot) = lifted.and_then(|k| slots.get(k)) {
            let name = match slot {
                Slot::App(i) => &self.config.apps[*i].name,
                Slot::Folder(name) => name,
            };
            label = Some((format!("Moving {name}\u{2026}"), None));
        }
        let message = (n == 0).then_some("Right-click an app, then Pin");
        div()
            .id("radial")
            .track_focus(&self.focus)
            .key_context("Launcher")
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && !this.undo_drag(window, cx) {
                    this.hide(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.radial_press(cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.radial_release(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.radial_release(cx)),
            )
            .size(px(full))
            .relative()
            .font_family("Segoe UI")
            .text_color(rgb(TEXT))
            .child(
                div()
                    .absolute()
                    .left(px(half - edge - 8.0))
                    .top(px(half - edge - 8.0))
                    .size(px(2.0 * (edge + 8.0)))
                    .rounded_full()
                    .opacity(appear)
                    .bg(rgba(0x0b0c0f99)),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let center = bounds.center();
                        for w in &wedges {
                            if let Some(path) = w.path(center) {
                                window.paint_path(path, w.color());
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(marks)
            .child(
                div()
                    .absolute()
                    .left(px(half - hub + 6.0))
                    .top(px(half - hub + 6.0))
                    .size(px(2.0 * (hub - 6.0)))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(BG))
                    .text_center()
                    .when_some(label, |d, (main, sub)| {
                        d.when_some(sub, |d, sub| {
                            d.child(div().text_xs().text_color(rgb(DIM)).truncate().child(sub))
                        })
                        .child(
                            div()
                                .max_w(px(2.0 * (hub - 12.0)))
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .truncate()
                                .child(main),
                        )
                    }),
            )
            .when_some(message, |d, message| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(RADIUS_MD))
                                .bg(rgb(BG))
                                .text_sm()
                                .child(message),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let last = self.config.apps.len().saturating_sub(1);
        let rows = self.config.apps.iter().enumerate().map(|(i, app)| {
            h_flex()
                .id(("row", i))
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(RADIUS_MD))
                .border_2()
                .border_color(self.edit_border(i))
                .bg(rgb(CHIP))
                .hover(|s| s.bg(rgb(HOVER)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| this.open_actions(i, cx)),
                )
                .child(self.icon(&app.target, 20.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .child(app.name.clone()),
                )
                .child(
                    icon_button(("up", i), '\u{E70E}', i > 0).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this.config.move_up(i) {
                                this.changed(cx);
                            }
                        },
                    )),
                )
                .child(
                    icon_button(("down", i), '\u{E70D}', i < last).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this.config.move_down(i) {
                                this.changed(cx);
                            }
                        },
                    )),
                )
                .child(
                    icon_button(("remove", i), '\u{E711}', true).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if this.config.remove_app(i) {
                                this.changed(cx);
                            }
                        },
                    )),
                )
        });
        let columns = self.config.max_columns;
        let login = self.config.launch_at_login;
        v_flex()
            .flex_1()
            .min_h_0()
            .px(px(layout::PADDING))
            .pb(px(layout::PADDING))
            .gap_3()
            .child(
                v_flex()
                    .id("apps")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_1()
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(primary_button("add", "Add app…").on_click(cx.listener(
                        |_, _, window, cx| {
                            let picked = cx.prompt_for_paths(PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: true,
                                prompt: None,
                            });
                            cx.spawn_in(window, async move |this, cx| {
                                if let Ok(Ok(Some(paths))) = picked.await {
                                    this.update(cx, |this, cx| this.add_paths(&paths, cx)).ok();
                                }
                            })
                            .detach();
                        },
                    )))
                    .child(
                        primary_button("import-pins", "Import taskbar pins")
                            .on_click(cx.listener(|this, _, _, cx| this.import_pins(cx))),
                    ),
            )
            .child(
                setting_row("Max columns").child(
                    h_flex()
                        .gap_1()
                        .child(
                            icon_button("fewer", '\u{E738}', columns > 1).on_click(cx.listener(
                                |this, _, _, cx| {
                                    if this.config.step_columns(false) {
                                        this.changed(cx);
                                    }
                                },
                            )),
                        )
                        .child(div().w_6().text_center().child(columns.to_string()))
                        .child(
                            icon_button("more", '\u{E710}', columns < layout::MAX_COLUMNS)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.config.step_columns(true) {
                                        this.changed(cx);
                                    }
                                })),
                        ),
                ),
            )
            .child(
                setting_row("Launch at login").child(
                    switch("login", login)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_login(cx))),
                ),
            )
            .child(self.render_updates(cx))
            .child(
                h_flex()
                    .gap_2()
                    .child(open_config_button(cx))
                    .child(div().flex_1())
                    .child(button("quit", "Quit Popit").on_click(|_, _, cx| cx.quit())),
            )
            .into_any_element()
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> Div {
        let version = |text: String| div().text_sm().text_color(rgb(TEXT2)).child(text);
        if !update::ENABLED {
            return v_flex().child(version(format!(
                "Popit v{} · dev build, updates off",
                update::VERSION
            )));
        }
        let (text, action) = match &self.available {
            Some(r) if self.updating => (
                format!("Installing v{}…", r.version),
                div().into_any_element(),
            ),
            Some(r) => (
                format!("Popit v{} is available", r.version),
                primary_button("update", "Update and restart")
                    .on_click(cx.listener(|this, _, _, cx| this.install_update(cx)))
                    .into_any_element(),
            ),
            None => (
                format!("Popit v{}", update::VERSION),
                button("check", "Check now")
                    .on_click(
                        cx.listener(|this, _, _, cx| this.check_updates(CheckTrigger::User, cx)),
                    )
                    .into_any_element(),
            ),
        };
        let text = self.update_note.clone().unwrap_or(text);
        v_flex()
            .gap_3()
            .child(setting_row("Check for updates").child(
                switch("check-updates", self.config.check_updates).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.config.check_updates = !this.config.check_updates;
                        this.changed(cx);
                    },
                )),
            ))
            .child(setting_row("Include pre-releases").child(
                switch("prerelease", self.config.prerelease_updates).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.config.prerelease_updates = !this.config.prerelease_updates;
                        this.available = None;
                        this.update_note = None;
                        this.changed(cx);
                    },
                )),
            ))
            .child(
                h_flex()
                    .justify_between()
                    .child(version(text))
                    .child(action),
            )
    }
}

impl Render for Launcher {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.blanked || !self.session.is_shown() {
            return div().into_any_element();
        }
        if self.session.is_radial() {
            return self.render_radial(cx);
        }
        let settings = self.session.is_settings();
        let actions_index = self
            .session
            .actions_for()
            .filter(|&i| i < self.config.apps.len());
        let actions_app = actions_index.map(|i| self.config.apps[i].name.clone());
        let header = h_flex()
            .h(px(layout::HEADER_H))
            .flex_none()
            .px(px(layout::PADDING + 8.0))
            .text_xs()
            .text_color(rgb(DIM))
            .gap_2()
            .child(match (self.session.editing(), self.status_line()) {
                (Some(edit), _) => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(TEXT))
                    .child(format!(
                        "{}: {}|",
                        match edit.what {
                            Edited::Folder => "Folder",
                            Edited::App => "Rename",
                        },
                        edit.text
                    )),
                (None, Some((status, color))) => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(color))
                    .child(status.to_string()),
                (None, None) => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(TEXT))
                    .child(
                        match (settings, self.session.open_folder(), actions_app.as_deref()) {
                            (true, _, None) => "Settings".to_string(),
                            (true, _, Some(app)) => format!("Settings \u{203a} {app}"),
                            (false, _, Some(app)) => format!("Popit \u{203a} {app}"),
                            (false, Some(folder), None) => format!("Popit \u{203a} {folder}"),
                            (false, None, None) => "Popit".to_string(),
                        },
                    ),
            })
            .when(self.config_error.is_none(), |header| {
                let back = actions_app.is_some() || settings;
                header.child(
                    icon_button("settings", if back { '\u{E72B}' } else { '\u{E713}' }, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.session.actions_for().is_some() {
                                this.close_actions(cx);
                            } else {
                                this.toggle_settings(cx);
                            }
                        })),
                )
            });
        let body = if let Some(i) = actions_index {
            self.render_actions(i, cx)
        } else if settings {
            self.render_settings(cx)
        } else {
            self.render_drawer(cx)
        };
        v_flex()
            .id("launcher")
            .track_focus(&self.focus)
            .key_context("Launcher")
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.undo_drag(window, cx) {
                    return;
                }
                if this.session.editing().is_some() {
                    this.edit_key(e, cx);
                } else if e.keystroke.modifiers.control
                    && e.keystroke.key == ","
                    && this.config_error.is_none()
                {
                    this.toggle_settings(cx);
                } else if let Some(n) = tile_key(e).filter(|_| {
                    !this.session.is_settings()
                        && this.session.actions_for().is_none()
                        && this.config_error.is_none()
                }) {
                    this.open_slot(n, cx);
                } else if e.keystroke.key == "escape" {
                    if this.session.actions_for().is_some() {
                        this.close_actions(cx);
                    } else {
                        this.hide(cx);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_drag(None, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_drag(None, cx)),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.session.dropped();
                win::focus(win::hwnd(window));
                this.add_paths(paths.paths(), cx)
            }))
            .size_full()
            .font_family("Segoe UI")
            .text_color(rgb(TEXT))
            .bg(rgb(BG))
            .rounded(px(RADIUS_WINDOW))
            .overflow_hidden()
            .child(header)
            .child(body)
            .with_animation(
                (
                    if settings {
                        "fade-settings"
                    } else {
                        "fade-drawer"
                    },
                    self.fade_epoch as usize,
                ),
                Animation::new(Duration::from_millis(if self.animate { 160 } else { 1 }))
                    .with_easing(ease_out),
                |el, d| el.opacity(0.6 + 0.4 * d),
            )
            .into_any_element()
    }
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(4)
}

fn cell(inner: Stateful<Div>) -> AnyElement {
    div()
        .w(px(layout::CELL_W))
        .h(px(layout::CELL_H))
        .p(px(TILE_GAP))
        .child(inner)
        .into_any_element()
}

fn tile(
    id: impl Into<ElementId>,
    glyph: AnyElement,
    name: String,
    color: u32,
    base: u32,
    glow: f32,
) -> Stateful<Div> {
    v_flex()
        .id(id)
        .size_full()
        .items_center()
        .justify_center()
        .gap_1p5()
        .px_1()
        .rounded(px(RADIUS_MD))
        .bg(rgb(mix(base, color, glow)))
        .text_color(rgb(mix(TEXT2, ink_on(color), glow)))
        .cursor_pointer()
        .child(glyph)
        .child(
            div()
                .w(px(layout::CELL_W - 2.0 * TILE_GAP - 8.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .truncate()
                .child(name),
        )
}

struct DragGhost(String);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded(px(RADIUS_MD))
            .bg(rgb(HOVER))
            .text_color(rgb(TEXT))
            .text_sm()
            .child(self.0.clone())
    }
}

struct Wedge {
    inner: f32,
    outer: f32,
    from: Degrees,
    to: Degrees,
    rgb: u32,
    alpha: f32,
    shift: (f32, f32),
}

impl Wedge {
    fn new(
        inner: f32,
        outer: f32,
        mid: Degrees,
        half: f32,
        rgb: u32,
        alpha: f32,
        shift: (f32, f32),
    ) -> Self {
        Self {
            inner,
            outer,
            from: Degrees(mid.0 - half),
            to: Degrees(mid.0 + half),
            rgb,
            alpha,
            shift,
        }
    }

    fn color(&self) -> Rgba {
        rgba(self.rgb << 8 | (self.alpha * 255.0) as u32)
    }

    fn path(&self, center: gpui::Point<Pixels>) -> Option<Path> {
        let at = |r: f32, deg: f32| {
            let (sin, cos) = deg.to_radians().sin_cos();
            point(
                px(f32::from(center.x) + self.shift.0 + r * sin),
                px(f32::from(center.y) + self.shift.1 - r * cos),
            )
        };
        let (r0, r1, a0, a1) = (self.inner, self.outer, self.from.0, self.to.0);
        let mut b = PathBuilder::fill();
        let arc = |b: &mut PathBuilder, r: f32, large: bool, sweep: bool, to| {
            b.arc_to(point(px(r), px(r)), px(0.0), large, sweep, to)
        };
        if a1 - a0 >= 359.0 {
            b.move_to(at(r1, 0.0));
            arc(&mut b, r1, false, true, at(r1, 180.0));
            arc(&mut b, r1, false, true, at(r1, 360.0));
            b.line_to(at(r0, 360.0));
            arc(&mut b, r0, false, false, at(r0, 180.0));
            arc(&mut b, r0, false, false, at(r0, 0.0));
            b.close();
            return b.build().ok();
        }
        let c = fitted_corner_radius(r0, r1, (a1 - a0) / 2.0);
        let large = a1 - a0 > 180.0;
        if c < 0.5 {
            b.move_to(at(r1, a0));
            arc(&mut b, r1, large, true, at(r1, a1));
            b.line_to(at(r0, a1));
            arc(&mut b, r0, large, false, at(r0, a0));
            b.close();
            return b.build().ok();
        }
        let (d1, d0) = (
            (c / (r1 - c)).asin().to_degrees(),
            (c / (r0 + c)).asin().to_degrees(),
        );
        let (l1, l0) = (
            ((r1 - c).powi(2) - c * c).sqrt(),
            ((r0 + c).powi(2) - c * c).sqrt(),
        );
        b.move_to(at(r1, a0 + d1));
        arc(&mut b, r1, large, true, at(r1, a1 - d1));
        arc(&mut b, c, false, true, at(l1, a1));
        b.line_to(at(l0, a1));
        arc(&mut b, c, false, true, at(r0, a1 - d0));
        arc(&mut b, r0, large, false, at(r0, a0 + d0));
        arc(&mut b, c, false, true, at(l0, a0));
        b.line_to(at(l1, a0));
        arc(&mut b, c, false, true, at(r1, a0 + d1));
        b.close();
        b.build().ok()
    }
}

fn fitted_corner_radius(r0: f32, r1: f32, half_deg: f32) -> f32 {
    CORNER
        .min((r1 - r0) / 2.0 - 0.5)
        .min(r0 * half_deg.to_radians().sin() - 0.5)
        .max(0.0)
}

fn shell_icon_blocking(target: &Target) -> (Option<Arc<RenderImage>>, Option<u32>) {
    let mut color = None;
    let icon = win::load_icon(target, ICON_PX).and_then(|bgra| {
        color = dominant_color(&bgra.data);
        let buffer = image::RgbaImage::from_raw(bgra.width, bgra.height, bgra.data)?;
        Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
    });
    (icon, color)
}

fn dominant_color(bgra: &[u8]) -> Option<u32> {
    let (mut sum, mut weight, mut opaque) = ([0.0f32; 3], 0.0f32, 0.0f32);
    for p in bgra.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128) {
        let c = [p[2] as f32, p[1] as f32, p[0] as f32];
        let sat = (c.iter().cloned().fold(0.0, f32::max) - c.iter().cloned().fold(255.0, f32::min))
            / 255.0;
        for k in 0..3 {
            sum[k] += c[k] * sat * sat;
        }
        weight += sat * sat;
        opaque += 1.0;
    }
    if weight < 0.05 * opaque.max(1.0) {
        return None;
    }
    let mean = sum.map(|s| s / weight);
    let lum = 0.2126 * mean[0] + 0.7152 * mean[1] + 0.0722 * mean[2];
    let lift = if lum < 60.0 { 60.0 / lum.max(1.0) } else { 1.0 };
    let [r, g, b] = mean.map(|v| (v * lift).min(255.0).round() as u32);
    Some(r << 16 | g << 8 | b)
}

fn luminance(c: u32) -> f32 {
    let [r, g, b] = [16, 8, 0].map(|s| (c >> s & 0xff) as f32);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ink_on(c: u32) -> u32 {
    if luminance(c) > 150.0 { BG } else { 0xffffff }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = ((a >> s & 0xff) as f32, (b >> s & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn shade(c: u32, k: f32) -> u32 {
    let [r, g, b] = [16, 8, 0].map(|s| ((c >> s & 0xff) as f32 * k) as u32);
    r << 16 | g << 8 | b
}

fn v_flex() -> Div {
    div().flex().flex_col()
}

fn h_flex() -> Div {
    div().flex().flex_row().items_center()
}

fn tile_key(e: &KeyDownEvent) -> Option<usize> {
    match e.keystroke.key.as_bytes() {
        [d @ b'1'..=b'9'] if !e.is_held && !e.keystroke.modifiers.modified() => {
            Some((d - b'1') as usize)
        }
        _ => None,
    }
}

fn setting_row(label: &'static str) -> Div {
    h_flex().justify_between().text_sm().child(label)
}

fn button(id: &'static str, label: &'static str) -> Stateful<Div> {
    tinted_button(id, label, TEXT, CHIP, HOVER)
}

fn primary_button(id: &'static str, label: &'static str) -> Stateful<Div> {
    tinted_button(id, label, BG, TEXT, 0xffffff)
}

// One `hover` call: gpui panics on a second one in debug builds.
fn tinted_button(
    id: &'static str,
    label: &'static str,
    text: u32,
    bg: u32,
    hover: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(RADIUS_SM))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(text))
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .cursor_pointer()
        .child(label)
}

fn switch(id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(40.))
        .h(px(22.))
        .px(px(3.))
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .bg(rgb(if on { GOOD } else { CHIP }))
        .cursor_pointer()
        .child(
            div()
                .size(px(16.))
                .rounded_full()
                .bg(rgb(if on { TEXT } else { DIM })),
        )
}

fn icon_button(id: impl Into<ElementId>, glyph: char, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_SM))
        .font_family(SYMBOLS)
        .text_size(px(12.))
        .when(enabled, |b| b.cursor_pointer().hover(|s| s.bg(rgb(HOVER))))
        .when(!enabled, |b| b.opacity(0.3))
        .child(glyph.to_string())
}

fn open_config_button(cx: &mut Context<Launcher>) -> Stateful<Div> {
    button("open-config", "Open config file").on_click(cx.listener(|this, _, _, cx| {
        cx.open_with_system(this.file.path());
        this.hide(cx);
    }))
}

#[cfg(test)]
mod launcher_tests;

#[cfg(test)]
mod tests {
    // Not a glob: gpui exports its own `test` macro, which would shadow the std one.
    use super::{
        BG, DIM, Degrees, WHEEL_GAP, Wedge, dominant_color, ink_on, layout, luminance, mix, shade,
    };
    use gpui::{point, px};

    #[test]
    fn every_wedge_shape_builds_a_path() {
        let center = point(px(230.0), px(230.0));
        for (n, half) in [
            (1, 180.0),
            (2, 90.0 - WHEEL_GAP / 2.0),
            (6, 30.0 - WHEEL_GAP / 2.0),
            (12, 15.0 - WHEEL_GAP / 2.0),
        ] {
            for k in 0..n {
                let w = Wedge::new(
                    54.0,
                    142.0,
                    layout::wedge_deg(k, n),
                    half,
                    0x1b1d23,
                    1.0,
                    (0.0, 0.0),
                );
                assert!(w.path(center).is_some(), "wheel of {n}, wedge {k}");
            }
        }
        assert!(
            Wedge::new(150.0, 160.0, Degrees(0.0), 6.0, 0, 1.0, (0.0, 0.0))
                .path(center)
                .is_some()
        );
    }

    #[test]
    fn dim_text_reads_on_the_ground() {
        let lin = |c: u32, s: u32| {
            let v = (c >> s & 0xff) as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let lum = |c: u32| 0.2126 * lin(c, 16) + 0.7152 * lin(c, 8) + 0.0722 * lin(c, 0);
        let ratio = (lum(DIM) + 0.05) / (lum(BG) + 0.05);
        assert!(ratio >= 4.5, "DIM on BG is {ratio:.2}:1");
    }

    #[test]
    fn mix_blends_channel_by_channel() {
        assert_eq!(mix(0x000000, 0xff8040, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xff8040, 1.0), 0xff8040);
        assert_eq!(mix(0x102030, 0x304050, 0.5), 0x203040);
    }

    #[test]
    fn an_icon_takes_its_saturated_colour_and_ignores_grey_and_clear_pixels() {
        let px = [
            0x20, 0x40, 0xe0, 0xff, 0x80, 0x80, 0x80, 0xff, 0x00, 0xff, 0x00, 0x00,
        ];
        assert_eq!(dominant_color(&px), Some(0xe04020));
        assert_eq!(
            dominant_color(&[0x80, 0x80, 0x80, 0xff]),
            None,
            "grey has no colour"
        );
        assert_eq!(dominant_color(&[]), None);
        let dark = dominant_color(&[0x00, 0x00, 0x40, 0xff]).unwrap();
        assert!(luminance(dark) >= 50.0);
    }

    #[test]
    fn ink_reads_on_the_colour_it_sits_on() {
        assert_eq!(ink_on(0xf59f00), BG, "dark text on amber");
        assert_eq!(ink_on(0x1c7ed6), 0xffffff, "white on blue");
        assert_eq!(shade(0xe0a040, 0.5), 0x705020);
    }
}
