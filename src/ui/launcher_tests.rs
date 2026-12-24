use super::*;
use crate::config::tests::{Scratch, touch};
use crate::layout::PxPerLogical;
use crate::visibility::REOPEN_GUARD;
use core::prelude::v1::test; // the glob above brings gpui's own `test`, which would expand forever
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use std::cell::Cell;
use std::rc::Rc;

fn missing_app(name: &str) -> AppEntry {
    let path = format!(r"C:\popit-test\{name}.exe");
    let mut a = AppEntry::from_path(std::path::Path::new(&path));
    a.pinned = true;
    a
}

fn of(apps: &[&str]) -> Config {
    Config {
        apps: apps.iter().map(|n| missing_app(n)).collect(),
        ..Config::default()
    }
}

fn with_a_pinned_folder() -> Config {
    let mut config = of(&["A", "B", "C"]);
    config.apps[0].folder = FolderName::new("Work");
    config.pinned_folders = vec!["Work".into()];
    config
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    dir: &Scratch,
    config: Config,
) -> (Entity<Launcher>, &'a mut VisualTestContext) {
    let path = dir.file("config.toml");
    config::save(&path, &config).unwrap();
    let (l, cx) = cx.add_window_view(|window, cx| Launcher::new(path, None, window, cx));
    l.update_in(cx, |l, window, cx| l.toggle(window, cx));
    cx.run_until_parked();
    l.update(cx, |l, cx| {
        l.animate = false;
        cx.notify();
    });
    cx.run_until_parked();
    (l, cx)
}

fn reopen(l: &Entity<Launcher>, cx: &mut VisualTestContext) {
    std::thread::sleep(REOPEN_GUARD + Duration::from_millis(20));
    l.update_in(cx, |l, window, cx| l.toggle(window, cx));
    cx.run_until_parked();
}

fn names(c: &Config, surface: Surface) -> Vec<String> {
    c.slots(surface)
        .iter()
        .map(|s| match s {
            Slot::App(i) => c.apps[*i].name.clone(),
            Slot::Folder(f) => f.clone(),
        })
        .collect()
}

fn shown(l: &Entity<Launcher>, cx: &mut VisualTestContext, surface: Surface) -> Vec<String> {
    l.read_with(cx, |l, _| names(&l.config, surface))
}

fn config_on_disk(dir: &Scratch) -> Config {
    config::load(&dir.file("config.toml")).unwrap()
}

fn on_disk(dir: &Scratch, surface: Surface) -> Vec<String> {
    names(&config_on_disk(dir), surface)
}

fn edit_outside(dir: &Scratch, config: &Config) {
    config::save(&dir.file("config.toml"), config).unwrap();
    touch(&dir.file("config.toml"));
}

fn fail_saves(dir: &Scratch) {
    std::fs::create_dir(dir.file("config.toml.tmp")).unwrap();
}

fn status(l: &Entity<Launcher>, cx: &mut VisualTestContext) -> Option<String> {
    l.read_with(cx, |l, _| l.session.status().map(str::to_string))
}

fn is_shown(l: &Entity<Launcher>, cx: &mut VisualTestContext) -> bool {
    l.read_with(cx, |l, _| l.session.is_shown())
}

fn windows_shown() -> usize {
    win::SHOWN.with(|n| n.get())
}

fn lift_first_over_last(l: &mut Launcher) {
    let last = l.config.slots(Surface::Radial).len() - 1;
    let mut at = win::cursor_pos();
    at.x += 1000;
    let r = l.session.radial_mut().unwrap();
    r.drag = Some(Drag {
        from: 0,
        at,
        lifted: false,
    });
    r.selected = Some(last);
    assert!(l.drag_radial());
}

fn open_radial(l: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    assert!(
        l.session
            .open_radial(PhysicalPoint { x: 0, y: 0 }, PxPerLogical(1.0))
    );
    window.focus(&l.focus, cx);
    cx.notify();
}

fn carry_first_over_last(l: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    open_radial(l, window, cx);
    lift_first_over_last(l);
}

fn let_go_of_the_keys(l: &mut Launcher, cx: &mut Context<Launcher>) {
    l.radial_tick(false, cx);
}

fn tile(k: usize) -> gpui::Point<Pixels> {
    point(
        px(layout::PADDING + (k as f32 + 0.5) * layout::CELL_W),
        px(layout::HEADER_H + 0.5 * layout::CELL_H),
    )
}

fn first_in_open_folder() -> gpui::Point<Pixels> {
    tile(0) + point(px(0.0), px(layout::CELL_H + layout::PANEL_PAD))
}

fn outside() -> gpui::Point<Pixels> {
    point(px(-60.0), px(-60.0))
}

fn pick_up(cx: &mut VisualTestContext, from: gpui::Point<Pixels>) {
    let (left, none) = (MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(from, left, none);
    cx.simulate_mouse_move(from + point(px(12.0), px(0.0)), left, none);
}

fn move_held(cx: &mut VisualTestContext, to: gpui::Point<Pixels>) {
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
}

fn release(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
}

fn drag(cx: &mut VisualTestContext, from: usize, to: usize) {
    pick_up(cx, tile(from));
    move_held(cx, tile(to));
}

fn finish_slides(l: &Entity<Launcher>, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(SLIDE_TIME); // animations read the test clock
    l.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn assert_no_launch_error(l: &Entity<Launcher>, cx: &mut VisualTestContext) {
    cx.run_until_parked();
    assert_eq!(status(l, cx), None);
}

#[gpui::test]
fn a_failed_save_is_not_reported_as_pinned(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-pin-fails");
    let mut config = of(&["A"]);
    config.apps[0].folder = FolderName::new("Work");
    let (l, cx) = open(cx, &dir, config);
    fail_saves(&dir);
    l.update(cx, |l, cx| l.toggle_folder_pin("Work", cx));
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not save settings"), "said: {said}");
}

#[gpui::test]
fn a_folder_pin_that_saved_is_news(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-pin-saves");
    let mut config = of(&["A"]);
    config.apps[0].folder = FolderName::new("Work");
    let (l, cx) = open(cx, &dir, config);
    let before = windows_shown();
    l.update(cx, |l, cx| l.toggle_folder_pin("Work", cx));
    cx.run_until_parked();
    assert!(windows_shown() > before, "the drawer is sized again");
    l.read_with(cx, |l, _| {
        assert_eq!(l.status_line(), Some(("Work pinned to the radial", TEXT2)));
    });
    l.update(cx, |l, cx| l.toggle_folder_pin("Work", cx));
    l.read_with(cx, |l, _| {
        assert_eq!(
            l.status_line(),
            Some(("Work unpinned from the radial", TEXT2))
        );
    });
}

#[gpui::test]
fn a_reload_is_not_reported_as_pinned(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-pin-reload");
    let mut config = of(&["A"]);
    config.apps[0].folder = FolderName::new("Work");
    let (l, cx) = open(cx, &dir, config.clone());
    l.update(cx, |l, _| l.session.set_news("an older message".into()));
    edit_outside(&dir, &config);
    let before = windows_shown();
    l.update(cx, |l, cx| l.toggle_folder_pin("Work", cx));
    cx.run_until_parked();
    assert_eq!(
        status(&l, cx).as_deref(),
        Some("Config reloaded: repeat your edit")
    );
    assert!(windows_shown() > before, "the drawer fits the new list");
}

#[gpui::test]
fn errors_are_red_and_news_is_not(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-colours");
    let (l, cx) = open(cx, &dir, of(&["A"]));
    l.update(cx, |l, _| {
        assert_eq!(l.status_line(), None);
        l.login_error = Some("no login".into());
        assert_eq!(l.status_line(), Some(("no login", DANGER)));
        l.radial_error = Some("no space".into());
        assert_eq!(l.status_line(), Some(("no space", DANGER)));
        l.session.set_status("boom".into());
        assert_eq!(l.status_line(), Some(("boom", DANGER)));
        l.session.set_news("done".into());
        assert_eq!(l.status_line(), Some(("done", TEXT2)));
    });
}

#[gpui::test]
fn a_reload_does_not_move_a_rename_to_another_app(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-rename");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update(cx, |l, cx| l.start_rename(0, cx));
    edit_outside(&dir, &of(&["B", "A"]));
    l.update(cx, |l, cx| {
        // A stale file makes toggle_login return before it touches the real login entry.
        assert!(l.file.stale());
        l.toggle_login(cx);
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(on_disk(&dir, Surface::Drawer), ["B", "A"]);
}

#[gpui::test]
fn enter_saves_a_rename(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-enter");
    let (l, cx) = open(cx, &dir, of(&["A"]));
    l.update(cx, |l, cx| l.start_rename(0, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("b enter");
    assert_eq!(on_disk(&dir, Surface::Drawer), ["Ab"]);
}

#[gpui::test]
fn a_reload_closes_a_rename_a_folder_edit_and_the_actions(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-modes");
    let (l, cx) = open(cx, &dir, of(&["A"]));
    l.update(cx, |l, cx| {
        l.start_rename(0, cx);
        l.reload(cx);
        assert!(l.session.editing().is_none(), "the rename");
        l.start_folder_edit(0, cx);
        l.reload(cx);
        assert!(l.session.editing().is_none(), "the folder edit");
        l.open_actions(0, cx);
        l.reload(cx);
        assert_eq!(l.session.actions_for(), None);
    });
}

#[gpui::test]
fn a_reload_during_a_drag_leaves_nothing_to_undo(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-reload-drag");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    drag(cx, 0, 1);
    edit_outside(&dir, &of(&["C", "D"]));
    l.update(cx, |l, cx| l.reload(cx));
    assert!(l.read_with(cx, |l, _| l.drag.is_none()));
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&l, cx, Surface::Drawer), ["C", "D"]);
}

#[gpui::test]
fn esc_puts_order_folders_and_pinned_folders_back(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-esc-drawer");
    let (l, cx) = open(cx, &dir, with_a_pinned_folder());
    l.update(cx, |l, cx| l.toggle_folder("Work", cx));
    cx.run_until_parked();
    pick_up(cx, first_in_open_folder());
    move_held(cx, tile(2));
    assert_eq!(shown(&l, cx, Surface::Drawer), ["B", "C", "A"]);
    assert!(l.read_with(cx, |l, _| l.config.pinned_folders.is_empty()));
    finish_slides(&l, cx);
    move_held(cx, tile(0));
    assert_eq!(shown(&l, cx, Surface::Drawer), ["A", "B", "C"]);
    let before = windows_shown();
    cx.simulate_keystrokes("escape");
    assert!(windows_shown() > before, "the window fits the old list");
    assert_eq!(
        l.read_with(cx, |l, _| l.config.clone()),
        with_a_pinned_folder()
    );
    assert_eq!(config_on_disk(&dir), with_a_pinned_folder());
    assert!(is_shown(&l, cx), "the popup stays open");
    l.read_with(cx, |l, _| {
        assert!(l.drag.is_none() && l.slides.is_empty());
    });
    move_held(cx, tile(1));
    release(cx, tile(1));
    assert_eq!(
        l.read_with(cx, |l, _| l.config.clone()),
        with_a_pinned_folder()
    );
    assert_eq!(config_on_disk(&dir), with_a_pinned_folder());
    assert_no_launch_error(&l, cx);
    cx.simulate_keystrokes("escape");
    assert!(!is_shown(&l, cx), "a second Esc closes");
}

#[gpui::test]
fn esc_on_a_tile_that_crossed_nothing_leaves_the_popup_open(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-esc-held");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    pick_up(cx, tile(0));
    cx.simulate_keystrokes("escape");
    assert!(is_shown(&l, cx));
    release(cx, tile(0));
    assert_no_launch_error(&l, cx);
}

#[gpui::test]
fn esc_undoes_a_drag_before_it_closes_a_rename(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-esc-rename");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update(cx, |l, cx| l.start_rename(0, cx));
    cx.run_until_parked();
    pick_up(cx, tile(0));
    cx.simulate_keystrokes("escape");
    assert!(l.read_with(cx, |l, _| l.session.editing().is_some()));
    cx.simulate_keystrokes("escape");
    assert!(l.read_with(cx, |l, _| l.session.editing().is_none()));
    assert!(is_shown(&l, cx));
}

#[gpui::test]
fn a_crossing_closes_an_open_rename(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-drag-rename");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update(cx, |l, cx| l.start_rename(0, cx));
    cx.run_until_parked();
    drag(cx, 0, 1);
    cx.simulate_keystrokes("x enter");
    release(cx, tile(1));
    assert_eq!(on_disk(&dir, Surface::Drawer), ["B", "A"]);
}

#[gpui::test]
fn hiding_during_a_drawer_drag_saves_the_order(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-hide-drag");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    drag(cx, 0, 1);
    assert_eq!(on_disk(&dir, Surface::Drawer), ["A", "B"]);
    l.update(cx, |l, cx| l.hide(cx));
    assert_eq!(on_disk(&dir, Surface::Drawer), ["B", "A"]);
    l.read_with(cx, |l, _| {
        assert!(l.drag.is_none() && l.slides.is_empty());
    });
}

#[gpui::test]
fn hiding_during_a_drag_keeps_a_file_edited_meanwhile_and_says_so(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-hide-stale");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update(cx, |l, _| l.session.set_news("an older message".into()));
    drag(cx, 0, 1);
    edit_outside(&dir, &of(&["C", "D"]));
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    assert_eq!(shown(&l, cx, Surface::Drawer), ["C", "D"]);
    assert_eq!(on_disk(&dir, Surface::Drawer), ["C", "D"]);
    assert_eq!(
        status(&l, cx).as_deref(),
        Some("Config reloaded: repeat your edit")
    );
}

#[gpui::test]
fn a_release_outside_the_window_ends_the_drag(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-release-out");
    let (l, cx) = open(cx, &dir, of(&["A", "B", "C"]));
    drag(cx, 0, 1);
    assert_eq!(
        shown(&l, cx, Surface::Drawer),
        ["B", "A", "C"],
        "the simulated drag works"
    );
    move_held(cx, outside());
    release(cx, outside());
    assert!(l.read_with(cx, |l, _| l.drag.is_none()));
    assert!(l.read_with(cx, |l, _| l.before_drag.is_none()));
    assert_eq!(on_disk(&dir, Surface::Drawer), ["B", "A", "C"]);
    drag(cx, 0, 2);
    assert_eq!(shown(&l, cx, Surface::Drawer), ["A", "C", "B"]);
}

#[gpui::test]
fn a_drag_cut_short_by_hiding_is_over_at_the_next_open(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-cut-short");
    let (l, cx) = open(cx, &dir, of(&["A", "B", "C"]));
    pick_up(cx, tile(0));
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    cx.simulate_mouse_move(tile(2), None, Modifiers::none());
    assert_eq!(shown(&l, cx, Surface::Drawer), ["A", "B", "C"]);
}

#[gpui::test]
fn esc_in_a_radial_opened_after_a_cut_short_drag_closes_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-cut-radial");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    pick_up(cx, tile(0));
    l.update(cx, |l, cx| l.hide(cx));
    l.update_in(cx, |l, window, cx| l.show_radial(window, cx));
    cx.run_until_parked();
    assert!(l.read_with(cx, |l, _| l.session.radial().is_some()));
    cx.simulate_keystrokes("escape");
    assert!(!is_shown(&l, cx));
}

#[gpui::test]
fn opening_the_radial_during_a_drawer_drag_saves_the_order(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-over-drag");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    drag(cx, 0, 1);
    l.update_in(cx, |l, window, cx| l.show_radial(window, cx));
    cx.executor().advance_clock(BLANK_FRAME_SETTLE);
    cx.run_until_parked();
    assert_eq!(on_disk(&dir, Surface::Drawer), ["B", "A"]);
    assert!(l.read_with(cx, |l, _| l.session.radial().is_some()));
    cx.simulate_keystrokes("escape");
    assert!(!is_shown(&l, cx), "Esc there closes the radial");
    assert_eq!(on_disk(&dir, Surface::Drawer), ["B", "A"]);
}

#[gpui::test]
fn opening_the_radial_during_a_drag_says_that_an_edited_file_won(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-over-stale");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    drag(cx, 0, 1);
    edit_outside(&dir, &of(&["C", "D"]));
    l.update_in(cx, |l, window, cx| l.show_radial(window, cx));
    assert_eq!(shown(&l, cx, Surface::Radial), ["C", "D"]);
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    assert_eq!(
        status(&l, cx).as_deref(),
        Some("Config reloaded: repeat your edit")
    );
}

#[gpui::test]
fn opening_the_radial_during_a_drag_shows_a_broken_config_file(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-over-broken");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    drag(cx, 0, 1);
    std::fs::write(dir.file("config.toml"), "apps = 3").unwrap();
    touch(&dir.file("config.toml"));
    let before = windows_shown();
    l.update_in(cx, |l, window, cx| l.show_radial(window, cx));
    cx.executor().advance_clock(BLANK_FRAME_SETTLE);
    cx.run_until_parked();
    l.read_with(cx, |l, _| {
        assert!(l.config_error.is_some());
        assert!(l.session.is_shown() && l.session.radial().is_none());
        assert_eq!(l.session.status(), None, "nothing was reloaded");
    });
    assert_eq!(windows_shown() - before, 1, "the error panel, no radial");
}

#[gpui::test]
fn the_radial_opens_on_a_file_edited_meanwhile(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-fresh");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    edit_outside(&dir, &of(&["C", "D"]));
    l.update_in(cx, |l, window, cx| l.show_radial(window, cx));
    assert_eq!(shown(&l, cx, Surface::Radial), ["C", "D"]);
    assert_eq!(status(&l, cx), None);
}

#[gpui::test]
fn esc_gives_the_radial_order_back(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-esc-radial");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, carry_first_over_last);
    assert_eq!(shown(&l, cx, Surface::Radial), ["B", "A"]);
    let redraws = Rc::new(Cell::new(0));
    let seen = redraws.clone();
    cx.update(|_, cx| {
        cx.observe(&l, move |_, _| seen.set(seen.get() + 1))
            .detach()
    });
    cx.simulate_keystrokes("escape");
    assert!(redraws.get() > 0, "the old order is drawn");
    assert_eq!(shown(&l, cx, Surface::Radial), ["A", "B"]);
    assert_eq!(on_disk(&dir, Surface::Radial), ["A", "B"]);
    l.update(cx, |l, cx| {
        let r = l.session.radial().expect("the radial stays open");
        assert!(r.drag.is_none() && r.slide.is_empty());
        let_go_of_the_keys(l, cx);
        assert_eq!(l.session.launching(), None);
        assert!(!l.session.is_shown());
    });
}

#[gpui::test]
fn a_second_esc_closes_the_radial(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-esc-twice");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, carry_first_over_last);
    cx.simulate_keystrokes("escape");
    assert!(is_shown(&l, cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_shown(&l, cx));
}

#[gpui::test]
fn a_taskbar_click_saves_the_new_radial_order(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-taskbar");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, carry_first_over_last);
    l.update_in(cx, |l, window, cx| l.toggle(window, cx));
    assert_eq!(on_disk(&dir, Surface::Radial), ["B", "A"]);
}

#[gpui::test]
fn a_release_outside_the_radial_drops_the_wedge(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-out");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, carry_first_over_last);
    cx.run_until_parked();
    release(cx, outside());
    assert!(l.read_with(cx, |l, _| l.session.radial().unwrap().drag.is_none()));
    assert_eq!(on_disk(&dir, Surface::Radial), ["B", "A"]);
}

#[gpui::test]
fn one_exe_twice_reorders_like_any_other(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-twice");
    let two = |name: &str| {
        let mut a = missing_app("chrome");
        a.name = name.into();
        a.args = Some(format!("--profile-directory={name}"));
        a
    };
    let config = Config {
        apps: vec![two("Work"), two("Home")],
        ..Config::default()
    };
    let (l, cx) = open(cx, &dir, config);
    l.update_in(cx, carry_first_over_last);
    assert_eq!(shown(&l, cx, Surface::Radial), ["Home", "Work"]);
}

#[gpui::test]
fn letting_go_after_a_dropped_drag_launches_nothing(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-dropped");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, |l, window, cx| {
        carry_first_over_last(l, window, cx);
        l.radial_release(cx);
        let_go_of_the_keys(l, cx);
        assert_eq!(l.session.launching(), None);
        assert!(!l.session.is_shown());
    });
}

#[gpui::test]
fn letting_go_during_a_drag_drops_the_wedge_and_launches_nothing(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-mid-drag");
    let mut config = of(&["A", "B"]);
    config.apps[1].folder = FolderName::new("Work");
    config.apps[1].pinned = false;
    config.pinned_folders = vec!["Work".into()];
    let (l, cx) = open(cx, &dir, config);
    l.update_in(cx, |l, window, cx| {
        carry_first_over_last(l, window, cx);
        let_go_of_the_keys(l, cx);
        assert_eq!(l.session.launching(), None);
        assert!(!l.session.is_shown());
    });
    assert_eq!(
        on_disk(&dir, Surface::Radial),
        ["Work"],
        "A was dropped into the folder"
    );
}

#[gpui::test]
fn letting_go_during_a_second_press_launches_nothing(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-second-press");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, |l, window, cx| {
        carry_first_over_last(l, window, cx);
        l.radial_release(cx);
        l.radial_press(cx);
        assert!(!l.lifted() && l.session.radial().unwrap().drag.is_some());
        let_go_of_the_keys(l, cx);
        assert_eq!(l.session.launching(), None);
        assert!(!l.session.is_shown());
    });
    assert_no_launch_error(&l, cx); // hiding forgets a launch, its error still comes
}

#[gpui::test]
fn a_click_on_a_wedge_still_launches_after_a_drag(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-click-after");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, |l, window, cx| {
        carry_first_over_last(l, window, cx);
        l.radial_release(cx);
        l.radial_press(cx);
        l.radial_release(cx);
        assert!(l.session.launching().is_some());
        let_go_of_the_keys(l, cx);
        assert!(l.session.is_shown(), "the launch hides it, once it is done");
    });
}

#[gpui::test]
fn letting_go_without_a_drag_launches_the_wedge(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-let-go");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, |l, window, cx| {
        open_radial(l, window, cx);
        l.radial_tick(true, cx);
        assert!(l.session.radial().is_some() && l.session.launching().is_none());
        l.session.radial_mut().unwrap().selected = Some(0);
        let_go_of_the_keys(l, cx);
        assert_eq!(l.session.launching(), Some(0));
    });
}

#[gpui::test]
fn a_failed_windows_menu_does_not_bring_popit_back(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-menu");
    let (l, cx) = open(cx, &dir, of(&["Gone"]));
    cx.executor().allow_parking(); // the menu answers from its own thread
    l.update(cx, |l, cx| l.open_actions(0, cx));
    cx.run_until_parked();
    l.update(cx, |l, cx| {
        l.shell_menu(0, cx);
        l.hide(cx);
    });
    let before = windows_shown();
    for _ in 0..200 {
        cx.run_until_parked();
        if !l.read_with(cx, |l, _| l.explorer_menu_open) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.run_until_parked();
    assert!(
        !l.read_with(cx, |l, _| l.explorer_menu_open),
        "the menu answered"
    );
    assert!(!is_shown(&l, cx));
    assert_eq!(windows_shown() - before, 0, "window shown while hidden");
    reopen(&l, cx);
    assert!(status(&l, cx).is_some(), "the next open tells the error");
}

#[gpui::test]
fn a_radial_drop_on_an_edited_file_leaves_the_radial_in_place(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-stale");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, carry_first_over_last);
    cx.run_until_parked();
    edit_outside(&dir, &of(&["A", "B"]));
    let before = windows_shown();
    l.update(cx, |l, cx| l.radial_release(cx));
    cx.run_until_parked();
    assert!(l.read_with(cx, |l, _| l.session.radial().is_some()));
    assert_eq!(windows_shown() - before, 0);
    l.update(cx, |l, cx| {
        lift_first_over_last(l);
        l.hide(cx);
    });
    reopen(&l, cx);
    assert_eq!(status(&l, cx), None, "the edit was repeated and saved");
}

#[gpui::test]
fn an_error_that_came_while_hidden_shows_at_the_next_open_only(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-hidden-error");
    let (l, cx) = open(cx, &dir, of(&["Gone"]));
    l.update(cx, |l, cx| {
        l.launch(0, cx);
        l.hide(cx);
    });
    cx.run_until_parked();
    reopen(&l, cx);
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not open"), "said: {said:?}");
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    assert_eq!(status(&l, cx), None);
}

#[gpui::test]
fn a_failed_save_in_the_radial_is_told_unless_a_later_one_works(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-error");
    let (l, cx) = open(cx, &dir, of(&["A", "B", "C"]));
    fail_saves(&dir);
    let drop_a_wedge = |l: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>| {
        carry_first_over_last(l, window, cx);
        l.radial_release(cx);
    };
    l.update_in(cx, drop_a_wedge);
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not save"), "said: {said:?}");

    l.update_in(cx, drop_a_wedge);
    std::fs::remove_dir(dir.file("config.toml.tmp")).unwrap();
    l.update(cx, |l, cx| {
        lift_first_over_last(l);
        l.hide(cx);
    });
    assert_eq!(
        config_on_disk(&dir),
        l.read_with(cx, |l, _| l.config.clone())
    );
    reopen(&l, cx);
    assert_eq!(status(&l, cx), None, "the file holds everything now");
}

#[gpui::test]
fn a_launch_that_fails_during_a_wedge_drag_drops_the_wedge_first(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-launch-drag");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    l.update_in(cx, |l, window, cx| {
        open_radial(l, window, cx);
        l.launch(0, cx);
        lift_first_over_last(l);
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&dir, Surface::Radial), ["B", "A"]);
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not open"), "said: {said:?}");
}

#[gpui::test]
fn a_launch_that_fails_during_a_press_still_shows_its_error(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-launch-press");
    let (l, cx) = open(cx, &dir, with_a_pinned_folder());
    l.update_in(cx, |l, window, cx| {
        open_radial(l, window, cx);
        l.launch(1, cx);
        let work = Slot::Folder("Work".into());
        let slots = l.config.slots(Surface::Radial);
        l.session.radial_mut().unwrap().selected = slots.iter().position(|s| *s == work);
        l.radial_press(cx);
    });
    cx.run_until_parked();
    assert!(is_shown(&l, cx));
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not open"), "said: {said:?}");
}

#[gpui::test]
fn a_save_that_fails_on_hiding_shows_at_the_next_open(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-hide-fails");
    let (l, cx) = open(cx, &dir, of(&["A", "B"]));
    drag(cx, 0, 1);
    fail_saves(&dir);
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not save"), "said: {said:?}");
}

#[gpui::test]
fn a_failed_radial_launch_shows_its_error_once(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-radial-launch");
    let (l, cx) = open(cx, &dir, of(&["Gone"]));
    let before = windows_shown();
    l.update_in(cx, |l, window, cx| {
        open_radial(l, window, cx);
        l.launch(0, cx);
    });
    cx.run_until_parked();
    assert_eq!(windows_shown() - before, 1, "placed as a drawer again");
    let said = status(&l, cx).unwrap_or_default();
    assert!(said.starts_with("Could not open"), "said: {said:?}");
    l.update(cx, |l, cx| l.hide(cx));
    reopen(&l, cx);
    assert_eq!(status(&l, cx), None);
}

fn pins(dir: &Scratch) -> PathBuf {
    let pins = dir.file("pins");
    std::fs::create_dir_all(&pins).unwrap();
    std::fs::write(pins.join("Tool.lnk"), "").unwrap();
    pins
}

#[gpui::test]
fn a_second_import_says_there_is_nothing_new(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-import");
    let (l, cx) = open(cx, &dir, of(&["A"]));
    let pins = pins(&dir);
    let written = || std::fs::metadata(dir.file("config.toml")).and_then(|m| m.modified());
    l.update(cx, |l, cx| {
        l.import_pins_from(&pins, cx);
        assert_eq!(l.status_line(), Some(("Added 1 taskbar pin", TEXT2)));
        let before = written().unwrap();
        l.import_pins_from(&pins, cx);
        assert_eq!(l.status_line(), Some(("No new taskbar pins", TEXT2)));
        assert_eq!(written().unwrap(), before, "the file is left alone");
    });
}

#[gpui::test]
fn an_import_that_did_not_save_keeps_the_save_error(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-import-fails");
    let (l, cx) = open(cx, &dir, of(&["A"]));
    let pins = pins(&dir);
    fail_saves(&dir);
    for _ in 0..2 {
        l.update(cx, |l, cx| l.import_pins_from(&pins, cx));
        let said = status(&l, cx).unwrap_or_default();
        assert!(said.starts_with("Could not save"), "said: {said:?}");
        l.update(cx, |l, _| l.session.set_status("a newer error".into()));
    }
    std::fs::remove_dir(dir.file("config.toml.tmp")).unwrap();
    l.update(cx, |l, cx| {
        l.import_pins_from(&pins, cx);
        assert_eq!(l.status_line(), Some(("No new taskbar pins", TEXT2)));
    });
    assert_eq!(on_disk(&dir, Surface::Drawer), ["A", "Tool"]);
}

#[gpui::test]
fn closing_forgets_the_hovered_tile(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-hover");
    let (l, cx) = open(cx, &dir, of(&["A"]));
    l.update(cx, |l, cx| {
        l.hovered = Some(("tile", 0));
        l.hide(cx);
        assert_eq!(l.hovered, None);
    });
}

#[gpui::test]
fn settings_opens_in_a_debug_build(cx: &mut TestAppContext) {
    let dir = Scratch::new("ui-settings");
    let (l, cx) = open(cx, &dir, of(&[]));
    l.update(cx, |l, cx| l.toggle_settings(cx));
    assert!(l.read_with(cx, |l, _| l.session.is_settings()));
}
