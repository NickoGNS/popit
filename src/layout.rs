pub const PADDING: f32 = 10.0;
pub const HEADER_H: f32 = 34.0;
pub const CELL_W: f32 = 80.0;
pub const CELL_H: f32 = 84.0;
pub const MIN_W: f32 = 200.0;
pub const EMPTY_SIZE: LogicalSize = LogicalSize::new(280.0, 150.0);
pub const ERROR_SIZE: LogicalSize = LogicalSize::new(380.0, 240.0);
pub const SETTINGS_SIZE: LogicalSize = LogicalSize::new(380.0, 520.0);
pub const MAX_COLUMNS: u8 = 12;
pub const RADIAL_SIZE: f32 = 460.0;
pub const RADIAL_RING: f32 = 98.0;
pub const WEDGE_ICON: f32 = 44.0;
pub const HUB_RADIUS: f32 = 54.0;
pub const WHEEL_RADIUS: f32 = 142.0;
pub const FAN_STEP_DEG: Degrees = Degrees(27.0);
pub const FAN_ARC_DEG: Degrees = Degrees(240.0);
pub const FAN_GAP: f32 = 20.0;
pub const FAN_DEPTH: f32 = 56.0;
pub const FAN_REACH: f32 = FAN_GAP + FAN_DEPTH;
pub const RADIAL_DEAD_ZONE: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Degrees(pub f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogicalSize {
    pub w: f32,
    pub h: f32,
}

impl LogicalSize {
    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalSize {
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PxPerLogical(pub f32);

impl PxPerLogical {
    pub fn physical_distance(self, logical: f32) -> f32 {
        logical * self.0
    }

    pub fn logical_distance(self, physical: f32) -> f32 {
        physical / self.0
    }

    pub fn physical(self, logical: f32) -> i32 {
        self.physical_distance(logical).round() as i32
    }

    pub fn logical(self, physical: i32) -> f32 {
        self.logical_distance(physical as f32)
    }
}

pub fn max_wedges() -> usize {
    (std::f32::consts::TAU * RADIAL_RING / (WEDGE_ICON + 6.0)).floor() as usize
}

fn clockwise_from_up(dx: f32, dy: f32) -> f32 {
    dx.atan2(-dy)
}

pub fn radial_pick(
    center: PhysicalPoint,
    cursor: PhysicalPoint,
    n: usize,
    dead_zone: f32,
) -> Option<usize> {
    let (dx, dy) = ((cursor.x - center.x) as f32, (cursor.y - center.y) as f32);
    if n == 0 || dx.hypot(dy) < dead_zone {
        return None;
    }
    let step = std::f32::consts::TAU / n as f32;
    let angle = (clockwise_from_up(dx, dy) + step / 2.0).rem_euclid(std::f32::consts::TAU);
    Some(((angle / step) as usize).min(n - 1))
}

pub fn fan_step_deg(m: usize) -> Degrees {
    Degrees(FAN_STEP_DEG.0.min(FAN_ARC_DEG.0 / m.max(1) as f32))
}

pub fn wedge_deg(slot: usize, n: usize) -> Degrees {
    Degrees(360.0 * slot as f32 / n as f32)
}

pub fn radial_child_pick(
    center: PhysicalPoint,
    cursor: PhysicalPoint,
    folder: Degrees,
    m: usize,
) -> Option<usize> {
    let (dx, dy) = ((cursor.x - center.x) as f32, (cursor.y - center.y) as f32);
    if m == 0 {
        return None;
    }
    let delta =
        (clockwise_from_up(dx, dy).to_degrees() - folder.0 + 180.0).rem_euclid(360.0) - 180.0;
    let i = (delta / fan_step_deg(m).0 + (m as f32 - 1.0) / 2.0).round();
    (i >= 0.0 && (i as usize) < m).then_some(i as usize)
}

pub fn grid(n: usize, max_cols: u8) -> (usize, usize) {
    if n == 0 {
        return (0, 0);
    }
    let cols = n.min(max_cols.clamp(1, MAX_COLUMNS) as usize);
    (cols, n.div_ceil(cols))
}

pub const PANEL_PAD: f32 = 8.0;

pub fn panel_height(members: usize, cols: usize) -> f32 {
    if members == 0 {
        return 0.0;
    }
    members.div_ceil(cols.max(1)) as f32 * CELL_H + 2.0 * PANEL_PAD
}

pub fn drawer_size(n: usize, max_cols: u8, open_folder: Option<usize>) -> LogicalSize {
    if n == 0 {
        return EMPTY_SIZE;
    }
    let (cols, rows) = grid(n, max_cols);
    LogicalSize {
        w: (PADDING * 2.0 + cols as f32 * CELL_W).max(MIN_W),
        h: HEADER_H + rows as f32 * CELL_H + panel_height(open_folder.unwrap_or(0), cols) + PADDING,
    }
}

pub const ACTION_ROW_H: f32 = 38.0;
pub const ACTION_ROWS: usize = 5;
pub const ACTIONS_MIN_W: f32 = 250.0;

pub fn actions_size(view: LogicalSize) -> LogicalSize {
    LogicalSize {
        w: view.w.max(ACTIONS_MIN_W),
        h: view
            .h
            .max(HEADER_H + ACTION_ROWS as f32 * ACTION_ROW_H + 2.0 * PADDING),
    }
}

pub fn room(work: PhysicalRect, px_per_logical: PxPerLogical, margin: f32) -> LogicalSize {
    LogicalSize {
        w: px_per_logical.logical(work.right - work.left) - 2.0 * margin,
        h: px_per_logical.logical(work.bottom - work.top) - 2.0 * margin,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

pub fn taskbar_edge(monitor: PhysicalRect, work: PhysicalRect, cursor: PhysicalPoint) -> Edge {
    let insets = [
        (monitor.bottom - work.bottom, Edge::Bottom),
        (work.top - monitor.top, Edge::Top),
        (work.left - monitor.left, Edge::Left),
        (monitor.right - work.right, Edge::Right),
    ];
    let (inset, edge) = insets.into_iter().max_by_key(|(i, _)| *i).unwrap();
    if inset > 0 {
        return edge;
    }
    [
        (monitor.bottom - cursor.y, Edge::Bottom),
        (cursor.y - monitor.top, Edge::Top),
        (cursor.x - monitor.left, Edge::Left),
        (monitor.right - cursor.x, Edge::Right),
    ]
    .into_iter()
    .min_by_key(|(d, _)| *d)
    .unwrap()
    .1
}

pub fn work_without_bar(monitor: PhysicalRect, bar: PhysicalRect) -> PhysicalRect {
    let mut work = monitor;
    if bar.right - bar.left >= bar.bottom - bar.top {
        if bar.top <= monitor.top {
            work.top = bar.bottom.clamp(monitor.top, monitor.bottom);
        } else {
            work.bottom = bar.top.clamp(monitor.top, monitor.bottom);
        }
    } else if bar.left <= monitor.left {
        work.left = bar.right.clamp(monitor.left, monitor.right);
    } else {
        work.right = bar.left.clamp(monitor.left, monitor.right);
    }
    work
}

pub fn place(
    cursor: PhysicalPoint,
    monitor: PhysicalRect,
    work: PhysicalRect,
    size: PhysicalSize,
    margin: i32,
) -> PhysicalPoint {
    let PhysicalSize { w, h } = size;
    let edge = taskbar_edge(monitor, work, cursor);
    let (x, y) = match edge {
        Edge::Bottom => (cursor.x - w / 2, work.bottom - margin - h),
        Edge::Top => (cursor.x - w / 2, work.top + margin),
        Edge::Left => (work.left + margin, cursor.y - h / 2),
        Edge::Right => (work.right - margin - w, cursor.y - h / 2),
    };
    PhysicalPoint {
        x: x.min(work.right - margin - w).max(work.left + margin),
        y: y.min(work.bottom - margin - h).max(work.top + margin),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: PhysicalRect = PhysicalRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    const fn work(left: i32, top: i32, right: i32, bottom: i32) -> PhysicalRect {
        PhysicalRect {
            left,
            top,
            right,
            bottom,
        }
    }
    const fn pt(x: i32, y: i32) -> PhysicalPoint {
        PhysicalPoint { x, y }
    }
    const fn size(w: i32, h: i32) -> PhysicalSize {
        PhysicalSize { w, h }
    }

    #[test]
    fn grid_shapes() {
        assert_eq!(grid(0, 6), (0, 0));
        assert_eq!(grid(3, 6), (3, 1));
        assert_eq!(grid(6, 6), (6, 1));
        assert_eq!(grid(7, 6), (6, 2));
        assert_eq!(grid(5, 0), (1, 5));
        assert_eq!(grid(40, 255), (12, 4));
    }

    #[test]
    fn drawer_sizes() {
        assert_eq!(drawer_size(0, 6, None), EMPTY_SIZE);
        assert_eq!(
            drawer_size(1, 6, None),
            LogicalSize::new(MIN_W, HEADER_H + CELL_H + PADDING)
        );
        assert_eq!(
            drawer_size(7, 6, None),
            LogicalSize::new(
                PADDING * 2.0 + 6.0 * CELL_W,
                HEADER_H + 2.0 * CELL_H + PADDING
            )
        );
        assert_eq!(
            drawer_size(7, 6, Some(7)).h - drawer_size(7, 6, None).h,
            2.0 * CELL_H + 2.0 * PANEL_PAD
        );
    }

    #[test]
    fn the_action_list_grows_a_small_window_but_never_shrinks_a_big_one() {
        let small = drawer_size(1, 6, None);
        let grown = actions_size(small);
        assert!(
            grown.w >= ACTIONS_MIN_W && grown.h >= HEADER_H + ACTION_ROWS as f32 * ACTION_ROW_H
        );
        assert_eq!(actions_size(SETTINGS_SIZE), SETTINGS_SIZE);
    }

    #[test]
    fn a_window_never_takes_more_than_the_work_area() {
        let fits = room(work(0, 0, 1920, 1032), PxPerLogical(1.5), 8.0);
        assert_eq!(fits, LogicalSize::new(1264.0, 672.0));
        let tall = drawer_size(100, 6, None);
        assert!(
            tall.h > fits.h,
            "a drawer of 100 apps is why the grid scrolls"
        );
    }

    #[test]
    fn the_widest_fan_fits_the_radial_window() {
        let lift_and_shadow = 10.0;
        let reach = WHEEL_RADIUS + FAN_REACH + lift_and_shadow;
        assert!(reach <= RADIAL_SIZE / 2.0, "fan reaches {reach}");
    }

    #[test]
    fn the_wheel_holds_as_many_icons_as_fit_round_the_ring() {
        assert_eq!(max_wedges(), 12);
    }

    #[test]
    fn pixels_round_to_nearest_and_back() {
        let at_150 = PxPerLogical(1.5);
        assert_eq!(at_150.physical(688.0), 1032);
        assert_eq!(at_150.logical(1032), 688.0);
        assert_eq!(at_150.physical(0.5), 1);
    }

    #[test]
    fn a_point_at_a_wedge_angle_picks_that_wedge() {
        let c = pt(500, 500);
        for n in [1, 2, 3, 5, 12] {
            for k in 0..n {
                let (sin, cos) = wedge_deg(k, n).0.to_radians().sin_cos();
                let at = pt(
                    500 + (200.0 * sin).round() as i32,
                    500 - (200.0 * cos).round() as i32,
                );
                assert_eq!(radial_pick(c, at, n, 10.0), Some(k), "wedge {k} of {n}");
            }
        }
    }

    #[test]
    fn fan_children_pick_by_direction() {
        let c = pt(500, 500);
        let east = Degrees(90.0);
        let up = Degrees(0.0);
        assert_eq!(radial_child_pick(c, pt(600, 500), east, 3), Some(1));
        assert_eq!(
            radial_child_pick(c, pt(600, 450), east, 3),
            Some(0),
            "above is earlier"
        );
        assert_eq!(radial_child_pick(c, pt(600, 550), east, 3), Some(2));
        assert_eq!(
            radial_child_pick(c, pt(400, 500), east, 3),
            None,
            "behind the folder"
        );
        assert_eq!(radial_child_pick(c, pt(600, 500), east, 0), None);
        assert_eq!(radial_child_pick(c, pt(480, 400), up, 2), Some(0));
        assert_eq!(radial_child_pick(c, pt(520, 400), up, 2), Some(1));
    }

    #[test]
    fn edge_from_inset() {
        let c = pt(500, 500);
        assert_eq!(taskbar_edge(MON, work(0, 0, 1920, 1032), c), Edge::Bottom);
        assert_eq!(taskbar_edge(MON, work(0, 48, 1920, 1080), c), Edge::Top);
        assert_eq!(taskbar_edge(MON, work(60, 0, 1920, 1080), c), Edge::Left);
        assert_eq!(taskbar_edge(MON, work(0, 0, 1860, 1080), c), Edge::Right);
    }

    #[test]
    fn edge_auto_hide_uses_cursor() {
        assert_eq!(taskbar_edge(MON, MON, pt(900, 1070)), Edge::Bottom);
        assert_eq!(taskbar_edge(MON, MON, pt(900, 5)), Edge::Top);
        assert_eq!(taskbar_edge(MON, MON, pt(3, 500)), Edge::Left);
        assert_eq!(taskbar_edge(MON, MON, pt(1915, 500)), Edge::Right);
    }

    #[test]
    fn place_each_edge() {
        let s = size(200, 100);
        assert_eq!(
            place(pt(900, 1050), MON, work(0, 0, 1920, 1032), s, 8),
            pt(800, 1032 - 8 - 100)
        );
        assert_eq!(
            place(pt(900, 20), MON, work(0, 48, 1920, 1080), s, 8),
            pt(800, 56)
        );
        assert_eq!(
            place(pt(20, 500), MON, work(60, 0, 1920, 1080), s, 8),
            pt(68, 450)
        );
        assert_eq!(
            place(pt(1900, 500), MON, work(0, 0, 1860, 1080), s, 8),
            pt(1860 - 8 - 200, 450)
        );
    }

    #[test]
    fn place_auto_hide_clears_the_bar() {
        let carved = work_without_bar(MON, work(0, 1032, 1920, 1080));
        assert_eq!(
            place(pt(900, 1056), MON, carved, size(200, 100), 8),
            pt(800, 1032 - 8 - 100)
        );
    }

    #[test]
    fn place_clamps_at_corners() {
        let w = work(0, 0, 1920, 1032);
        assert_eq!(place(pt(5, 1050), MON, w, size(200, 100), 8), pt(8, 924));
        assert_eq!(
            place(pt(1915, 1050), MON, w, size(200, 100), 8),
            pt(1712, 924)
        );
        let tall = work(0, 0, 1860, 1080);
        assert_eq!(
            place(pt(1900, 1075), MON, tall, size(200, 300), 8),
            pt(1652, 772)
        );
        assert_eq!(
            place(pt(1900, 2), MON, tall, size(200, 300), 8),
            pt(1652, 8)
        );
    }

    #[test]
    fn bar_rect_carves_work_area() {
        assert_eq!(
            work_without_bar(MON, work(0, 1032, 1920, 1080)),
            work(0, 0, 1920, 1032)
        );
        assert_eq!(
            work_without_bar(MON, work(0, 1078, 1920, 1126)),
            work(0, 0, 1920, 1078)
        );
        assert_eq!(
            work_without_bar(MON, work(-2, -2, 1922, 48)),
            work(0, 48, 1920, 1080)
        );
        assert_eq!(
            work_without_bar(MON, work(0, 0, 60, 1080)),
            work(60, 0, 1920, 1080)
        );
        assert_eq!(
            work_without_bar(MON, work(1860, 0, 1920, 1080)),
            work(0, 0, 1860, 1080)
        );
    }

    #[test]
    fn radial_pick_by_direction() {
        let c = pt(500, 500);
        assert_eq!(radial_pick(c, pt(500, 400), 4, 10.0), Some(0));
        assert_eq!(radial_pick(c, pt(600, 500), 4, 10.0), Some(1));
        assert_eq!(radial_pick(c, pt(500, 600), 4, 10.0), Some(2));
        assert_eq!(radial_pick(c, pt(400, 500), 4, 10.0), Some(3));
        assert_eq!(radial_pick(c, pt(490, 400), 4, 10.0), Some(0));
        assert_eq!(radial_pick(c, pt(505, 497), 4, 10.0), None);
        assert_eq!(radial_pick(c, pt(500, 400), 0, 10.0), None);
        assert_eq!(radial_pick(c, pt(500, 400), 1, 10.0), Some(0));
        assert_eq!(radial_pick(c, pt(500, 600), 1, 10.0), Some(0));
    }

    #[test]
    fn place_on_offset_monitor() {
        let mon = PhysicalRect {
            left: 757,
            top: 1440,
            right: 2293,
            bottom: 2304,
        };
        let p = place(pt(1500, 2290), mon, mon, size(300, 200), 8);
        assert_eq!(p.x, 1350);
        assert!(p.y + 200 <= 2304 - 8 && p.y >= 1440);
    }
}
