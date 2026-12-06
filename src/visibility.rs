use std::time::{Duration, Instant};

/// A taskbar click on our button first blurs the drawer, then delivers a toggle.
/// A toggle this soon after a hide is that same click and must not re-open it.
pub const REOPEN_GUARD: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Hidden { since: Instant },
    Shown,
}

impl Visibility {
    pub fn hide(self, now: Instant) -> Self {
        match self {
            Self::Shown => Self::Hidden { since: now },
            hidden => hidden,
        }
    }

    pub fn toggle(self, now: Instant) -> Self {
        match self {
            Self::Shown => Self::Hidden { since: now },
            Self::Hidden { since } if now.duration_since(since) < REOPEN_GUARD => self,
            Self::Hidden { .. } => Self::Shown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_shows_and_hides() {
        let t = Instant::now();
        let hidden = Visibility::Hidden { since: t };
        let shown = hidden.toggle(t + Duration::from_secs(1));
        assert_eq!(shown, Visibility::Shown);
        let t2 = t + Duration::from_secs(2);
        assert_eq!(shown.toggle(t2), Visibility::Hidden { since: t2 });
    }

    #[test]
    fn toggle_right_after_blur_stays_hidden() {
        let t = Instant::now();
        let blurred = Visibility::Shown.hide(t);
        assert_eq!(blurred, Visibility::Hidden { since: t });
        assert_eq!(blurred.toggle(t + Duration::from_millis(120)), blurred);
        assert_eq!(
            blurred.toggle(t + REOPEN_GUARD),
            Visibility::Shown,
            "a later click opens it again"
        );
    }

    #[test]
    fn hide_keeps_first_hide_time() {
        let t = Instant::now();
        let hidden = Visibility::Hidden { since: t };
        assert_eq!(hidden.hide(t + Duration::from_secs(5)), hidden);
    }
}
