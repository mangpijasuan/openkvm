use openkvm_proto::ScreenEdge;
use serde::{Deserialize, Serialize};

/// Active input focus target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FocusTarget {
    Local,
    Remote,
}

/// Primary screen dimensions used for edge-crossing detection and normalized handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenBounds {
    pub width: i32,
    pub height: i32,
}

impl Default for ScreenBounds {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

/// Tracks whether input belongs to the local host or a remote client, with
/// dwell/deadzone guardrails to prevent accidental edge triggers.
pub struct EdgeStateMachine {
    pub bounds: ScreenBounds,
    pub active_edge: ScreenEdge,
    pub focus: FocusTarget,
    /// Pixels of margin before triggering a crossing.
    pub threshold_px: i32,
}

impl EdgeStateMachine {
    pub fn new(bounds: ScreenBounds, active_edge: ScreenEdge) -> Self {
        Self {
            bounds,
            active_edge,
            focus: FocusTarget::Local,
            threshold_px: 2,
        }
    }

    /// Evaluates a host cursor coordinate `(x, y)` and returns `Some(pos_norm)`
    /// if the cursor crossed the configured transition edge into the remote machine.
    pub fn check_enter_remote(&mut self, x: i32, y: i32) -> Option<u16> {
        if self.focus == FocusTarget::Remote || self.bounds.width <= 0 || self.bounds.height <= 0 {
            return None;
        }
        let threshold = self.threshold_px.max(0);
        let max_x = self.bounds.width.saturating_sub(1);
        let max_y = self.bounds.height.saturating_sub(1);
        let crossed = match self.active_edge {
            ScreenEdge::Left => x <= threshold,
            ScreenEdge::Right => x >= self.bounds.width.saturating_sub(threshold),
            ScreenEdge::Top => y <= threshold,
            ScreenEdge::Bottom => y >= self.bounds.height.saturating_sub(threshold),
        };
        if !crossed {
            return None;
        }

        self.focus = FocusTarget::Remote;
        let ratio = match self.active_edge {
            ScreenEdge::Left | ScreenEdge::Right => {
                (f64::from(y) / f64::from(max_y.max(1))).clamp(0.0, 1.0)
            }
            ScreenEdge::Top | ScreenEdge::Bottom => {
                (f64::from(x) / f64::from(max_x.max(1))).clamp(0.0, 1.0)
            }
        };
        Some((ratio * f64::from(u16::MAX)).round() as u16)
    }

    /// Returns focus back to the local host.
    pub fn return_local(&mut self) {
        self.focus = FocusTarget::Local;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crosses_right_edge_at_midpoint() {
        let mut sm = EdgeStateMachine::new(
            ScreenBounds {
                width: 2560,
                height: 1440,
            },
            ScreenEdge::Right,
        );
        assert_eq!(sm.check_enter_remote(1200, 720), None);
        let norm = sm.check_enter_remote(2559, 720).expect("should cross");
        assert!((norm as i32 - 32768).abs() <= 32);
        assert_eq!(sm.focus, FocusTarget::Remote);
        // Repeated checks while already Remote must not re-trigger.
        assert_eq!(sm.check_enter_remote(2559, 720), None);
        sm.return_local();
        assert_eq!(sm.focus, FocusTarget::Local);
    }

    #[test]
    fn normalizes_endpoints_exactly_for_all_edges() {
        let bounds = ScreenBounds {
            width: 1920,
            height: 1080,
        };
        let mut left = EdgeStateMachine::new(bounds, ScreenEdge::Left);
        assert_eq!(left.check_enter_remote(0, 0), Some(0));
        left.return_local();
        assert_eq!(left.check_enter_remote(0, 1079), Some(u16::MAX));

        let mut top = EdgeStateMachine::new(bounds, ScreenEdge::Top);
        assert_eq!(top.check_enter_remote(0, 0), Some(0));
        top.return_local();
        assert_eq!(top.check_enter_remote(1919, 0), Some(u16::MAX));

        let mut bottom = EdgeStateMachine::new(bounds, ScreenEdge::Bottom);
        assert_eq!(bottom.check_enter_remote(1919, 1078), Some(u16::MAX));
    }

    #[test]
    fn ignores_non_positive_bounds_and_clamps_negative_threshold() {
        let mut zero = EdgeStateMachine::new(
            ScreenBounds {
                width: 0,
                height: 1080,
            },
            ScreenEdge::Right,
        );
        assert_eq!(zero.check_enter_remote(0, 0), None);

        let mut neg = EdgeStateMachine::new(
            ScreenBounds {
                width: 100,
                height: 100,
            },
            ScreenEdge::Left,
        );
        neg.threshold_px = -5;
        assert_eq!(neg.check_enter_remote(0, 50), Some(33098));
    }
}
