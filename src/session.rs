use crate::layout::{self, PhysicalPoint, PxPerLogical};
use crate::visibility::{REOPEN_GUARD, Visibility};
use std::io;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Progress(f32);

impl Progress {
    pub const ZERO: Self = Self(0.0);
    pub const FULL: Self = Self(1.0);

    pub fn new(value: f32) -> Self {
        Self(value.clamp(0.0, 1.0))
    }

    pub fn get(self) -> f32 {
        self.0
    }

    pub fn toward(self, goal: Self, up: f32, down: f32) -> Self {
        if goal.0 > self.0 {
            Self::new((self.0 + up).min(goal.0))
        } else {
            Self::new((self.0 - down).max(goal.0))
        }
    }
}

#[derive(Clone, Copy)]
pub struct FanChildren(pub usize);

pub struct Radial {
    pub center: PhysicalPoint,
    pub px_per_logical: PxPerLogical,
    pub selected: Option<usize>,
    pub fan_child: Option<usize>,
    pub fan_folder: Option<usize>,
    pub fan_progress: Progress,
    pub open_progress: Progress,
    pub glow: Vec<Progress>,
    /// A press on a wedge: a click launches it, a drag lifts it and reorders live.
    pub drag: Option<Drag>,
    /// Degrees each wedge is still short of its place, easing to 0 after a reorder.
    pub slide: Vec<f32>,
    pub dragged: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Drag {
    /// Wedge being dragged: follows it as it passes the others.
    pub from: usize,
    pub at: PhysicalPoint,
    pub lifted: bool,
}

impl Radial {
    /// One frame of the slide; false once every wedge is home.
    pub fn step_slide(&mut self, instant: bool) -> bool {
        let mut moving = false;
        for s in &mut self.slide {
            if instant || s.abs() < 0.05 {
                *s = 0.0;
            } else {
                *s *= 0.72;
                moving = true;
            }
        }
        moving
    }

    pub fn point(&mut self, cursor: PhysicalPoint, slots: usize, fan: Option<FanChildren>) -> bool {
        let dist = ((cursor.x - self.center.x) as f32).hypot((cursor.y - self.center.y) as f32);
        match fan {
            Some(FanChildren(m))
                if self.px_per_logical.logical_distance(dist) >= layout::WHEEL_RADIUS
                    && self.fan_progress.get() > FAN_PICKABLE_AFTER =>
            {
                let folder = layout::wedge_deg(self.selected.unwrap_or(0), slots);
                let fan_child = layout::radial_child_pick(self.center, cursor, folder, m);
                let moved = fan_child != self.fan_child;
                self.fan_child = fan_child;
                moved
            }
            _ => {
                let dead_zone = self
                    .px_per_logical
                    .physical_distance(layout::RADIAL_DEAD_ZONE);
                let selected = layout::radial_pick(self.center, cursor, slots, dead_zone);
                let moved = selected != self.selected || self.fan_child.is_some();
                self.selected = selected;
                self.fan_child = None;
                moved
            }
        }
    }

    pub fn step_open(&mut self) -> bool {
        let before = self.open_progress;
        self.open_progress = self.open_progress.toward(Progress::FULL, OPEN_STEP, 0.0);
        before != self.open_progress
    }

    pub fn step_glow(&mut self, selected: Option<usize>, n: usize, snap: bool) -> bool {
        self.glow.resize(n, Progress::ZERO);
        let mut moved = false;
        for (k, g) in self.glow.iter_mut().enumerate() {
            let goal = if selected == Some(k) {
                Progress::FULL
            } else {
                Progress::ZERO
            };
            let next = if snap {
                goal
            } else {
                g.toward(goal, GLOW_UP, GLOW_DOWN)
            };
            moved |= next != *g;
            *g = next;
        }
        moved
    }

    pub fn step_fan(&mut self, folder: Option<usize>) -> bool {
        let before = (self.fan_folder, self.fan_progress);
        match folder {
            Some(slot) => {
                if self.fan_folder != Some(slot) {
                    self.fan_folder = Some(slot);
                    self.fan_progress = Progress::ZERO;
                }
                self.fan_progress = self.fan_progress.toward(Progress::FULL, FAN_OUT_STEP, 0.0);
            }
            None => {
                self.fan_progress =
                    self.fan_progress
                        .toward(Progress::ZERO, 0.0, 1.5 * FAN_OUT_STEP);
                if self.fan_progress == Progress::ZERO {
                    self.fan_folder = None;
                }
            }
        }
        before != (self.fan_folder, self.fan_progress)
    }
}

pub fn ease_glows<K: std::hash::Hash + Eq + Copy>(
    glows: &mut std::collections::HashMap<K, Progress>,
    hovered: Option<K>,
    snap: bool,
) -> bool {
    if let Some(k) = hovered {
        glows.entry(k).or_insert(Progress::ZERO);
    }
    let mut moved = false;
    glows.retain(|k, g| {
        let up = hovered == Some(*k);
        let goal = if up { Progress::FULL } else { Progress::ZERO };
        let next = if snap {
            goal
        } else {
            g.toward(goal, GLOW_UP, GLOW_DOWN)
        };
        moved |= next != *g;
        *g = next;
        up || next > Progress::ZERO
    });
    moved
}

const FAN_OUT_STEP: f32 = 0.125;
const OPEN_STEP: f32 = 0.17;
const GLOW_UP: f32 = 0.34;
const GLOW_DOWN: f32 = 0.2;
const FAN_PICKABLE_AFTER: f32 = 0.4;

pub enum View {
    Drawer,
    Settings,
    Radial(Radial),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Toggled {
    Opened,
    Closed,
    BlurClick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edited {
    App,
    Folder,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Editing {
    pub index: usize,
    pub text: String,
    pub what: Edited,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Blur {
    Ignore,
    Hide,
    Defer,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Settle {
    Wait,
    Hide,
    Done,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FailedIn {
    Drawer,
    Radial,
}

struct Status {
    text: String,
    kind: Kind,
    unseen: bool,
}

#[derive(PartialEq, Eq)]
enum Kind {
    News,
    LostEdit,
    Error,
}

pub struct Session {
    view: View,
    visibility: Visibility,
    editing: Option<Editing>,
    actions: Option<usize>,
    open_folder: Option<String>,
    status: Option<Status>,
    launching: Option<usize>,
    blur_pending: bool,
}

impl Session {
    pub fn new(now: Instant) -> Self {
        Self {
            view: View::Drawer,
            visibility: Visibility::Hidden {
                since: now - REOPEN_GUARD,
            },
            editing: None,
            actions: None,
            open_folder: None,
            status: None,
            launching: None,
            blur_pending: false,
        }
    }

    pub fn open_folder(&self) -> Option<&str> {
        self.open_folder.as_deref()
    }

    pub fn toggle_folder(&mut self, name: &str) {
        self.open_folder = (self.open_folder.as_deref() != Some(name)).then(|| name.to_string());
        self.clear_modes();
    }

    pub fn forget_missing_folder(&mut self, exists: impl Fn(&str) -> bool) {
        if self.open_folder.as_deref().is_some_and(|f| !exists(f)) {
            self.open_folder = None;
            self.clear_modes();
        }
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn is_settings(&self) -> bool {
        matches!(self.view, View::Settings)
    }

    pub fn is_radial(&self) -> bool {
        matches!(self.view, View::Radial(_))
    }

    pub fn is_shown(&self) -> bool {
        self.visibility == Visibility::Shown
    }

    pub fn editing(&self) -> Option<&Editing> {
        self.editing.as_ref()
    }

    pub fn actions_for(&self) -> Option<usize> {
        self.actions
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_ref().map(|s| s.text.as_str())
    }

    pub fn status_is_news(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.kind == Kind::News)
    }

    pub fn radial(&self) -> Option<&Radial> {
        match &self.view {
            View::Radial(r) if self.is_shown() => Some(r),
            _ => None,
        }
    }

    pub fn radial_mut(&mut self) -> Option<&mut Radial> {
        match &mut self.view {
            View::Radial(r) if self.visibility == Visibility::Shown => Some(r),
            _ => None,
        }
    }

    /// Settings stays up on blur: its file picker and Explorer drags take focus.
    pub fn hides_on_blur(&self) -> bool {
        self.is_shown() && matches!(self.view, View::Drawer)
    }

    pub fn blurred(&mut self, drag_may_start: bool) -> Blur {
        if !self.hides_on_blur() {
            return Blur::Ignore;
        }
        if !drag_may_start {
            return Blur::Hide;
        }
        if std::mem::replace(&mut self.blur_pending, true) {
            Blur::Ignore
        } else {
            Blur::Defer
        }
    }

    pub fn dropped(&mut self) {
        self.blur_pending = false;
    }

    pub fn settle(&mut self, left_down: bool, active: bool) -> Settle {
        if !self.blur_pending {
            return Settle::Done;
        }
        if left_down {
            return Settle::Wait;
        }
        self.blur_pending = false;
        if !active && self.hides_on_blur() {
            Settle::Hide
        } else {
            Settle::Done
        }
    }

    pub fn toggle(&mut self, now: Instant) -> Toggled {
        let was_shown = self.is_shown();
        match self.visibility.toggle(now) {
            Visibility::Shown => {
                self.open_drawer();
                Toggled::Opened
            }
            hidden => {
                self.visibility = hidden;
                if was_shown {
                    Toggled::Closed
                } else {
                    Toggled::BlurClick
                }
            }
        }
    }

    pub fn hide(&mut self, now: Instant) {
        self.visibility = self.visibility.hide(now);
        self.launching = None;
        self.blur_pending = false;
    }

    pub fn open_drawer(&mut self) {
        self.visibility = Visibility::Shown;
        self.view = View::Drawer;
        self.clear_modes();
        self.open_folder = None;
        self.status = self.status.take().filter(|s| s.unseen);
        if let Some(s) = &mut self.status {
            s.unseen = false;
        }
    }

    pub fn open_radial(&mut self, center: PhysicalPoint, px_per_logical: PxPerLogical) -> bool {
        if self.radial().is_some() {
            return false;
        }
        self.visibility = Visibility::Shown;
        self.view = View::Radial(Radial {
            center,
            px_per_logical,
            selected: None,
            fan_child: None,
            fan_folder: None,
            fan_progress: Progress::ZERO,
            open_progress: Progress::ZERO,
            glow: Vec::new(),
            drag: None,
            slide: Vec::new(),
            dragged: false,
        });
        self.clear_modes();
        true
    }

    pub fn toggle_settings(&mut self) {
        self.view = match self.view {
            View::Drawer => View::Settings,
            View::Settings => View::Drawer,
            View::Radial(_) => return,
        };
        self.clear_modes();
    }

    pub fn edited(&mut self) {
        self.clear_modes();
    }

    pub fn show_error_panel(&mut self) {
        if self.is_settings() {
            self.toggle_settings();
        }
        self.clear_modes();
    }

    pub fn open_actions(&mut self, index: usize) {
        self.actions = Some(index);
        self.editing = None;
    }

    pub fn close_actions(&mut self) -> bool {
        self.actions.take().is_some()
    }

    pub fn start_edit(&mut self, index: usize, what: Edited, text: String) {
        self.editing = Some(Editing { index, text, what });
        self.actions = None;
    }

    pub fn editing_mut(&mut self) -> Option<&mut Editing> {
        self.editing.as_mut()
    }

    pub fn end_edit(&mut self) -> Option<Editing> {
        self.editing.take()
    }

    pub fn set_status(&mut self, text: String) {
        self.put_status(text, Kind::Error);
    }

    pub fn set_news(&mut self, text: String) {
        self.put_status(text, Kind::News);
    }

    /// The next good save clears it, seen or not: the file then holds every edit.
    pub fn set_lost_edit(&mut self, text: String) {
        self.put_status(text, Kind::LostEdit);
    }

    fn put_status(&mut self, text: String, kind: Kind) {
        let unseen = !self.is_shown() || self.is_radial();
        self.status = Some(Status { text, kind, unseen });
    }

    pub fn saved(&mut self, result: io::Result<()>) {
        match result {
            Ok(()) => {
                let keep = |s: &Status| s.unseen && s.kind == Kind::Error;
                self.status = self.status.take().filter(keep);
            }
            Err(e) => self.set_lost_edit(format!("Could not save settings: {e}")),
        }
    }

    pub fn launching(&self) -> Option<usize> {
        self.launching
    }

    pub fn try_begin_launch(&mut self, index: usize) -> bool {
        self.launching.is_none() && {
            self.launching = Some(index);
            true
        }
    }

    pub fn end_launch(&mut self) {
        self.launching = None;
    }

    pub fn fail_launch(&mut self, error: String) -> FailedIn {
        self.launching = None;
        let failed_in = if self.is_radial() {
            self.view = View::Drawer;
            FailedIn::Radial
        } else {
            FailedIn::Drawer
        };
        self.set_status(error);
        failed_in
    }

    fn clear_modes(&mut self) {
        self.editing = None;
        self.actions = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_slid_wedge_eases_home_and_stops() {
        let mut r = Radial {
            center: pt(0, 0),
            px_per_logical: PxPerLogical(1.0),
            selected: None,
            fan_child: None,
            fan_folder: None,
            fan_progress: Progress::ZERO,
            open_progress: Progress::FULL,
            glow: Vec::new(),
            drag: None,
            slide: vec![90.0, -45.0, 0.0],
            dragged: false,
        };
        assert!(r.step_slide(false));
        assert!(r.slide[0] > 0.0 && r.slide[0] < 90.0 && r.slide[1] < 0.0);
        let mut frames = 0;
        while r.step_slide(false) {
            frames += 1;
            assert!(frames < 60, "never settles");
        }
        assert_eq!(r.slide, [0.0, 0.0, 0.0]);
        r.slide = vec![30.0];
        assert!(
            !r.step_slide(true) && r.slide == [0.0],
            "no animation: home at once"
        );
    }

    #[test]
    fn the_cursor_picks_a_wedge_then_a_child_then_a_wedge_again() {
        let mut r = Radial {
            center: pt(500, 500),
            px_per_logical: PxPerLogical(1.0),
            selected: None,
            fan_child: None,
            fan_folder: None,
            fan_progress: Progress::ZERO,
            open_progress: Progress::FULL,
            glow: Vec::new(),
            drag: None,
            slide: Vec::new(),
            dragged: false,
        };
        let at = |deg: f32, dist: f32| {
            let (sin, cos) = deg.to_radians().sin_cos();
            pt(
                500 + (dist * sin).round() as i32,
                500 - (dist * cos).round() as i32,
            )
        };
        let far = layout::WHEEL_RADIUS + 30.0;
        let fan = Some(FanChildren(2));
        assert!(r.point(at(180.0, 60.0), 2, None));
        assert_eq!((r.selected, r.fan_child), (Some(1), None));
        r.fan_progress = Progress::new(0.2);
        assert!(!r.point(at(166.5, far), 2, fan));
        assert_eq!((r.selected, r.fan_child), (Some(1), None));
        r.fan_progress = Progress::FULL;
        assert!(r.point(at(166.5, far), 2, fan));
        assert_eq!(r.fan_child, Some(0));
        assert!(r.point(at(193.5, far), 2, fan));
        assert_eq!(r.fan_child, Some(1));
        assert!(r.point(at(0.0, 60.0), 2, fan));
        assert_eq!((r.selected, r.fan_child), (Some(0), None));
        assert!(r.point(at(0.0, 10.0), 2, None));
        assert_eq!(r.selected, None);
    }

    fn pt(x: i32, y: i32) -> PhysicalPoint {
        PhysicalPoint { x, y }
    }

    fn open() -> (Session, Instant) {
        let t = Instant::now();
        let mut s = Session::new(t);
        assert_eq!(s.toggle(t), Toggled::Opened);
        (s, t)
    }

    #[test]
    fn starts_hidden_and_opens_on_the_first_click() {
        let t = Instant::now();
        let mut s = Session::new(t);
        assert!(!s.is_shown());
        assert_eq!(s.toggle(t), Toggled::Opened);
        assert!(s.is_shown());
        assert_eq!(s.toggle(t), Toggled::Closed);
        assert!(!s.is_shown());
    }

    #[test]
    fn the_click_that_blurred_the_drawer_does_not_reopen_it() {
        let (mut s, t) = open();
        s.hide(t);
        assert_eq!(s.toggle(t + Duration::from_millis(100)), Toggled::BlurClick);
        assert!(!s.is_shown());
        assert_eq!(s.toggle(t + REOPEN_GUARD), Toggled::Opened);
    }

    #[test]
    fn opening_the_drawer_clears_every_mode() {
        let (mut s, t) = open();
        s.open_actions(2);
        s.start_edit(2, Edited::App, "x".into());
        s.set_status("boom".into());
        s.toggle_settings();
        s.hide(t);
        s.open_drawer();
        assert!(s.is_shown() && !s.is_settings());
        assert!(s.actions_for().is_none() && s.editing().is_none() && s.status().is_none());
    }

    #[test]
    fn the_error_panel_replaces_settings_and_open_actions() {
        let (mut s, _) = open();
        s.toggle_settings();
        s.show_error_panel();
        assert!(!s.is_settings());
        s.open_actions(2);
        s.show_error_panel();
        assert!(s.actions_for().is_none());
    }

    #[test]
    fn actions_and_editing_exclude_each_other() {
        let (mut s, _) = open();
        s.open_actions(1);
        s.start_edit(1, Edited::App, "a".into());
        assert!(s.actions_for().is_none());
        assert_eq!(
            s.editing(),
            Some(&Editing {
                index: 1,
                text: "a".into(),
                what: Edited::App
            })
        );
        s.open_actions(0);
        assert!(s.editing().is_none());
        assert_eq!(s.actions_for(), Some(0));
        assert!(s.close_actions());
        assert!(!s.close_actions());
    }

    #[test]
    fn edits_and_view_changes_drop_actions_and_editing() {
        let (mut s, _) = open();
        s.start_edit(0, Edited::App, "a".into());
        s.edited();
        assert!(s.editing().is_none());
        s.open_actions(0);
        s.toggle_settings();
        assert!(s.is_settings() && s.actions_for().is_none());
        s.toggle_settings();
        assert!(!s.is_settings());
    }

    #[test]
    fn an_app_rename_can_be_typed_into_and_ended() {
        let (mut s, _) = open();
        s.start_edit(3, Edited::App, "ab".into());
        s.editing_mut().unwrap().text.pop();
        assert_eq!(
            s.end_edit(),
            Some(Editing {
                index: 3,
                text: "a".into(),
                what: Edited::App
            })
        );
        assert!(s.end_edit().is_none());
    }

    #[test]
    fn a_folder_edit_keeps_its_kind_and_a_rename_after_it_does_not_inherit_it() {
        let (mut s, _) = open();
        s.start_edit(1, Edited::Folder, "Wor".into());
        s.editing_mut().unwrap().text.push('k');
        let done = s.end_edit().unwrap();
        assert_eq!(
            (done.index, done.text.as_str(), done.what),
            (1, "Work", Edited::Folder)
        );
        s.start_edit(1, Edited::App, "x".into());
        assert_eq!(s.editing().map(|e| e.what), Some(Edited::App));
    }

    #[test]
    fn blur_hides_the_drawer_but_not_settings_or_a_hidden_window() {
        let (mut s, t) = open();
        assert!(s.hides_on_blur());
        s.toggle_settings();
        assert!(!s.hides_on_blur());
        s.toggle_settings();
        s.hide(t);
        assert!(!s.hides_on_blur());
    }

    #[test]
    fn blur_with_the_button_up_hides_at_once() {
        let (mut s, t) = open();
        assert_eq!(s.blurred(false), Blur::Hide);
        s.toggle_settings();
        assert_eq!(s.blurred(false), Blur::Ignore);
        s.toggle_settings();
        s.hide(t);
        assert_eq!(s.blurred(false), Blur::Ignore);
    }

    #[test]
    fn blur_with_the_button_held_waits_for_the_release_then_hides() {
        let (mut s, _) = open();
        assert_eq!(s.blurred(true), Blur::Defer);
        assert_eq!(s.blurred(true), Blur::Ignore);
        assert_eq!(s.settle(true, false), Settle::Wait);
        assert!(s.is_shown());
        assert_eq!(s.settle(false, false), Settle::Hide);
        assert_eq!(s.settle(false, false), Settle::Done);
    }

    #[test]
    fn a_deferred_blur_is_dropped_when_the_window_is_active_again() {
        let (mut s, _) = open();
        s.blurred(true);
        assert_eq!(s.settle(false, true), Settle::Done);
        assert_eq!(s.blurred(false), Blur::Hide);
    }

    #[test]
    fn a_drop_during_a_deferred_blur_keeps_the_drawer_open() {
        let (mut s, _) = open();
        assert_eq!(s.blurred(true), Blur::Defer);
        s.dropped();
        assert_eq!(s.settle(false, false), Settle::Done);
        assert!(s.is_shown());
    }

    #[test]
    fn a_deferred_blur_is_dropped_when_the_drawer_no_longer_hides_on_blur() {
        let (mut s, _) = open();
        s.blurred(true);
        s.toggle_settings();
        assert_eq!(s.settle(false, false), Settle::Done);
        let (mut s, t) = open();
        s.blurred(true);
        s.hide(t);
        assert_eq!(s.settle(true, false), Settle::Done);
    }

    #[test]
    fn radial_opens_once_and_clears_the_drawer_modes() {
        let (mut s, _) = open();
        s.open_actions(1);
        assert!(s.open_radial(pt(10, 20), PxPerLogical(1.5)));
        assert!(s.actions_for().is_none());
        let r = s.radial().expect("open");
        assert_eq!(
            (
                r.center.x,
                r.center.y,
                r.px_per_logical,
                r.selected,
                r.fan_child,
                r.fan_progress
            ),
            (10, 20, PxPerLogical(1.5), None, None, Progress::ZERO)
        );
        assert!(!s.open_radial(pt(0, 0), PxPerLogical(1.0)), "already open");
        assert_eq!(s.radial().unwrap().center.x, 10);
    }

    #[test]
    fn radial_is_gone_once_hidden() {
        let (mut s, t) = open();
        s.open_radial(pt(0, 0), PxPerLogical(1.0));
        s.hide(t);
        assert!(s.radial().is_none() && s.radial_mut().is_none());
        assert!(
            s.open_radial(pt(5, 5), PxPerLogical(1.0)),
            "a new one can open"
        );
    }

    #[test]
    fn the_wheel_opens_and_wedges_light_and_dim_over_a_few_frames() {
        let (mut s, _) = open();
        s.open_radial(pt(0, 0), PxPerLogical(1.0));
        let r = s.radial_mut().unwrap();
        while r.step_open() {}
        assert_eq!(r.open_progress, Progress::FULL);
        assert!(!r.step_open(), "fully open");
        assert!(r.step_glow(Some(1), 3, false));
        assert!(
            r.glow[1] > Progress::ZERO && r.glow[1] < Progress::FULL,
            "partway, not snapped"
        );
        let (zero, full) = (Progress::ZERO, Progress::FULL);
        while r.step_glow(Some(1), 3, false) {}
        assert_eq!(r.glow, vec![zero, full, zero]);
        while r.step_glow(Some(2), 3, false) {}
        assert_eq!(r.glow, vec![zero, zero, full]);
        r.step_glow(Some(0), 3, true);
        assert_eq!(r.glow, vec![full, zero, zero], "snap skips the easing");
    }

    #[test]
    fn progress_is_clamped_and_steps_toward_its_goal_at_the_given_rates() {
        assert_eq!(Progress::new(-0.5), Progress::ZERO);
        assert_eq!(Progress::new(1.5), Progress::FULL);
        assert_eq!(Progress::new(0.25).get(), 0.25);
        let half = Progress::new(0.5);
        assert_eq!(half.toward(Progress::FULL, 0.25, 0.1).get(), 0.75);
        assert_eq!(half.toward(Progress::FULL, 0.9, 0.1), Progress::FULL);
        assert_eq!(half.toward(Progress::ZERO, 0.25, 0.1).get(), 0.4);
        assert_eq!(half.toward(Progress::ZERO, 0.25, 0.9), Progress::ZERO);
        assert_eq!(half.toward(half, 0.25, 0.1), half, "at the goal it stays");
        assert_eq!(
            Progress::FULL.toward(Progress::FULL, 0.25, 0.0),
            Progress::FULL
        );
    }

    #[test]
    fn keyed_glows_rise_for_the_hovered_one_and_are_dropped_when_dark() {
        let mut g = std::collections::HashMap::new();
        assert!(
            !ease_glows(&mut g, None, false),
            "nothing hovered, nothing held"
        );
        assert!(ease_glows(&mut g, Some("a"), false));
        assert!(g["a"] > Progress::ZERO && g["a"] < Progress::FULL);
        while ease_glows(&mut g, Some("a"), false) {}
        assert_eq!(g["a"], Progress::FULL);
        ease_glows(&mut g, Some("b"), false);
        assert!(
            g["a"] < Progress::FULL && g["b"] > Progress::ZERO,
            "one falls as the other rises"
        );
        while ease_glows(&mut g, None, false) {}
        assert!(g.is_empty(), "dark glows are dropped");
        ease_glows(&mut g, Some("a"), true);
        assert_eq!(g["a"], Progress::FULL, "snap skips the easing");
    }

    #[test]
    fn the_fan_grows_out_and_folds_back_and_restarts_for_another_folder() {
        let (mut s, _) = open();
        s.open_radial(pt(0, 0), PxPerLogical(1.0));
        let r = s.radial_mut().unwrap();
        assert!(!r.step_fan(None), "nothing to fold");
        for _ in 0..8 {
            assert!(r.step_fan(Some(2)));
        }
        assert_eq!((r.fan_folder, r.fan_progress), (Some(2), Progress::FULL));
        assert!(!r.step_fan(Some(2)), "fully out");
        r.step_fan(Some(4));
        assert_eq!(
            (r.fan_folder, r.fan_progress),
            (Some(4), Progress::new(FAN_OUT_STEP))
        );
        while r.step_fan(None) {}
        assert_eq!((r.fan_folder, r.fan_progress), (None, Progress::ZERO));
    }

    #[test]
    fn folders_open_one_at_a_time_and_a_fresh_drawer_starts_closed() {
        let (mut s, _) = open();
        s.toggle_folder("Work");
        assert_eq!(s.open_folder(), Some("Work"));
        s.toggle_folder("Play");
        assert_eq!(s.open_folder(), Some("Play"));
        s.toggle_folder("Play");
        assert_eq!(s.open_folder(), None);
        s.toggle_folder("Work");
        s.open_drawer();
        assert_eq!(s.open_folder(), None);
    }

    #[test]
    fn an_open_folder_that_is_gone_is_closed_and_a_present_one_stays() {
        let (mut s, _) = open();
        s.forget_missing_folder(|_| false);
        assert_eq!(s.open_folder(), None);
        s.toggle_folder("Work");
        s.open_actions(2);
        s.forget_missing_folder(|f| f == "Work");
        assert_eq!((s.open_folder(), s.actions_for()), (Some("Work"), Some(2)));
        s.forget_missing_folder(|f| f == "Play");
        assert_eq!((s.open_folder(), s.actions_for()), (None, None));
    }

    #[test]
    fn a_failed_radial_launch_stays_open_as_the_drawer_with_the_error() {
        let (mut s, _) = open();
        s.open_radial(pt(0, 0), PxPerLogical(1.0));
        assert_eq!(
            s.fail_launch("no such file".into()),
            FailedIn::Radial,
            "needs the drawer's size"
        );
        assert!(s.is_shown(), "hiding here would swallow the error");
        assert!(s.radial().is_none() && !s.is_settings());
        assert_eq!(s.status(), Some("no such file"));
        s.hide(Instant::now());
        s.open_drawer();
        assert_eq!(s.status(), None, "the drawer already showed it");
    }

    #[test]
    fn an_error_nobody_saw_is_kept_for_one_opening_of_the_drawer() {
        let (mut s, t) = open();
        s.hide(t);
        s.set_status("no such file".into());
        s.saved(Ok(()));
        assert_eq!(s.status(), Some("no such file"), "a good save leaves it");
        s.open_drawer();
        assert_eq!(s.status(), Some("no such file"));
        s.hide(t);
        s.open_drawer();
        assert_eq!(s.status(), None, "seen once");

        s.open_radial(pt(0, 0), PxPerLogical(1.0));
        s.set_status("no menu".into());
        s.open_drawer();
        assert_eq!(s.status(), Some("no menu"), "the radial shows no status");

        s.hide(t);
        s.saved(Err(io::Error::other("Access is denied")));
        s.open_drawer();
        assert_eq!(
            s.status(),
            Some("Could not save settings: Access is denied")
        );

        s.hide(t);
        s.saved(Err(io::Error::other("Access is denied")));
        s.saved(Ok(()));
        s.open_drawer();
        assert_eq!(s.status(), None, "the good save took that edit along");
    }

    #[test]
    fn news_is_told_apart_from_errors_and_keeps_that_across_an_opening() {
        let (mut s, t) = open();
        s.hide(t);
        s.set_news("Added 1 taskbar pin".into());
        s.open_drawer();
        assert!(s.status_is_news());
        s.set_status("boom".into());
        assert!(!s.status_is_news());
    }

    #[test]
    fn a_good_save_clears_the_old_error_and_a_bad_one_says_why() {
        let (mut s, _) = open();
        s.set_status("Config reloaded: repeat your edit".into());
        s.saved(Ok(()));
        assert!(s.status().is_none(), "the retry worked");
        s.saved(Err(io::Error::other("Access is denied")));
        assert_eq!(
            s.status(),
            Some("Could not save settings: Access is denied")
        );
        s.saved(Ok(()));
        assert!(s.status().is_none());
    }

    #[test]
    fn a_failed_drawer_launch_just_shows_the_error() {
        let (mut s, _) = open();
        assert_eq!(s.fail_launch("no such file".into()), FailedIn::Drawer);
        assert!(s.is_shown());
        assert_eq!(s.status(), Some("no such file"));
    }

    #[test]
    fn a_launch_in_flight_marks_its_tile_and_ignores_a_repeat() {
        let (mut s, _) = open();
        assert!(s.try_begin_launch(3), "first press starts the launch");
        assert_eq!(s.launching(), Some(3), "the tile shows it is loading");
        assert!(!s.try_begin_launch(3), "a second press waits for the first");
        s.end_launch();
        assert_eq!(s.launching(), None);
        assert!(s.try_begin_launch(3));
        s.fail_launch("no such file".into());
        assert_eq!(s.launching(), None, "a failure clears it too");
        assert!(s.try_begin_launch(3));
        s.hide(Instant::now());
        assert_eq!(
            s.launching(),
            None,
            "a late result must not touch a closed or reopened popup"
        );
    }
}
