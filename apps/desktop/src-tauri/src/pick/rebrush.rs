use std::collections::HashMap;
use std::time::{Duration, Instant};

// =============================================================================
// Shake-to-Wake Dose Detector (Normal Selection Mode — zero MMB required!)
// =============================================================================
// - Stationary / calm aiming on a blue box: NEVER triggers.
// - Deliberate shake (>= 2 direction reversals within 650ms inside a ~140px local cluster,
//   total travel >= 75px): wakes Dose 1 (OmniParser v2 + Hover-Diff + Deep UIA).
// - Once Dose 1 results have landed, continuing to shake on the same region escalates to
//   Dose 2 (SAM 2.1 photo matting / multi-level menu drawer expansion / VLM arbitration).

pub const DOSE_CELL_PX: i32 = 128;
const SHAKE_WINDOW_MS: u64 = 650;
const SHAKE_MIN_LEG_PX: f64 = 18.0;
const SHAKE_MIN_PATH_PX: f64 = 75.0;
const SHAKE_MAX_RADIUS_PX: f64 = 145.0;
const DOSE2_COOLDOWN_MS: u64 = 3800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DoseCellKey {
    pub gx: i32,
    pub gy: i32,
}

impl DoseCellKey {
    pub fn from_point(x: i32, y: i32) -> Self {
        Self {
            gx: x.div_euclid(DOSE_CELL_PX),
            gy: y.div_euclid(DOSE_CELL_PX),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoseEscalation {
    /// Dose 1: Wake OmniParser v2 + Hover-Diff + Deep UIA on owning container/tile.
    Dose1Wake { cell: DoseCellKey, x: i32, y: i32 },
    /// Dose 2: Dose 1 already delivered & user keeps shaking -> Photo matting / Drawer expand / VLM boost.
    Dose2Boost { cell: DoseCellKey, x: i32, y: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellDosePhase {
    Idle,
    Dose1InFlight,
    Dose1Done,
    Dose2InFlight,
    Dose2Done { finished_at: Instant },
}

#[derive(Debug, Default)]
pub struct ShakeDoseDetector {
    samples: Vec<(i32, i32, Instant)>,
    cells: HashMap<DoseCellKey, CellDosePhase>,
    last_trigger_at: Option<Instant>,
}

impl ShakeDoseDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.cells.clear();
        self.last_trigger_at = None;
    }

    pub fn mark_dose1_complete(&mut self, cell: DoseCellKey, now: Instant) {
        self.cells.insert(cell, CellDosePhase::Dose1Done);
        // Clear pre-completion samples so ONLY fresh shaking AFTER Dose 1 results land
        // can escalate to Dose 2!
        self.samples.clear();
        self.last_trigger_at = Some(now);
    }

    pub fn mark_dose2_complete(&mut self, cell: DoseCellKey, now: Instant) {
        self.cells
            .insert(cell, CellDosePhase::Dose2Done { finished_at: now });
        self.samples.clear();
        self.last_trigger_at = Some(now);
    }

    /// Rolls back an `*InFlight` cell phase when the global `dose_inflight` lock is busy or
    /// worker spawn fails — prevents permanent cell deadlock!
    pub fn revert_dose_inflight(&mut self, cell: DoseCellKey) {
        match self.cells.get(&cell).copied() {
            Some(CellDosePhase::Dose1InFlight) => {
                self.cells.insert(cell, CellDosePhase::Idle);
            }
            Some(CellDosePhase::Dose2InFlight) => {
                self.cells.insert(cell, CellDosePhase::Dose1Done);
            }
            _ => {}
        }
    }

    /// Observes a cursor point `(x, y)` during normal Selection Mode hover.
    /// Returns `Some(DoseEscalation)` ONLY when the user actively shakes (`>= 2` reversals in `650ms`).
    pub fn observe(&mut self, x: i32, y: i32, now: Instant) -> Option<DoseEscalation> {
        // Drop samples older than SHAKE_WINDOW_MS
        let window = Duration::from_millis(SHAKE_WINDOW_MS);
        self.samples
            .retain(|&(_, _, ts)| now.saturating_duration_since(ts) <= window);

        // Ignore micro-jitter (< 4px) so stationary hand tremor NEVER accumulates shake energy
        if let Some(&(lx, ly, _)) = self.samples.last() {
            let d2 = ((x - lx) as i64).pow(2) + ((y - ly) as i64).pow(2);
            if d2 < 16 {
                return None;
            }
        }
        self.samples.push((x, y, now));
        if self.samples.len() > 64 {
            let excess = self.samples.len() - 64;
            self.samples.drain(..excess);
        }
        if self.samples.len() < 4 {
            return None;
        }

        // Brief debounce after a trigger so one shake doesn't double-fire on the very next sample
        if let Some(lt) = self.last_trigger_at {
            if now.saturating_duration_since(lt) < Duration::from_millis(220) {
                return None;
            }
        }

        // Analyze trajectory inside the 650ms window:
        // 1. Must stay roughly local around the shake centroid (not a huge cross-screen sweep)
        let n = self.samples.len() as f64;
        let cx = self.samples.iter().map(|s| s.0 as f64).sum::<f64>() / n;
        let cy = self.samples.iter().map(|s| s.1 as f64).sum::<f64>() / n;
        let max_r = self
            .samples
            .iter()
            .map(|s| ((s.0 as f64 - cx).powi(2) + (s.1 as f64 - cy).powi(2)).sqrt())
            .fold(0.0f64, f64::max);
        if max_r > SHAKE_MAX_RADIUS_PX {
            return None;
        }

        // 2. Count distinct reversals where each leg moved >= SHAKE_MIN_LEG_PX and turned >= 110 deg (dot < -0.35)
        let mut total_path = 0.0f64;
        let mut reversals = 0u32;
        let mut leg_origin = (self.samples[0].0, self.samples[0].1);
        let mut prev_leg_dir: Option<(f64, f64)> = None;
        let mut peak_leg_len = 0.0f64;

        for w in self.samples.windows(2) {
            let (x0, y0, _) = w[0];
            let (x1, y1, _) = w[1];
            let sdx = (x1 - x0) as f64;
            let sdy = (y1 - y0) as f64;
            let step = (sdx * sdx + sdy * sdy).sqrt();
            if step < 4.0 {
                continue;
            }
            total_path += step;

            let ldx = (x1 - leg_origin.0) as f64;
            let ldy = (y1 - leg_origin.1) as f64;
            let leg_dist = (ldx * ldx + ldy * ldy).sqrt();
            peak_leg_len = peak_leg_len.max(leg_dist);

            let step_dir = (sdx / step, sdy / step);
            if let Some((pdx, pdy)) = prev_leg_dir {
                let dot = pdx * step_dir.0 + pdy * step_dir.1;
                if dot < -0.35 && peak_leg_len >= SHAKE_MIN_LEG_PX {
                    reversals += 1;
                    leg_origin = (x0, y0);
                    peak_leg_len = step;
                    prev_leg_dir = Some(step_dir);
                }
            } else if leg_dist >= SHAKE_MIN_LEG_PX {
                prev_leg_dir = Some((ldx / leg_dist, ldy / leg_dist));
            }
        }

        if reversals < 2 || total_path < SHAKE_MIN_PATH_PX {
            return None;
        }

        let cell = DoseCellKey::from_point(cx.round() as i32, cy.round() as i32);
        let phase = self.cells.get(&cell).copied().unwrap_or(CellDosePhase::Idle);
        match phase {
            CellDosePhase::Idle => {
                self.cells.insert(cell, CellDosePhase::Dose1InFlight);
                self.samples.clear();
                self.last_trigger_at = Some(now);
                Some(DoseEscalation::Dose1Wake { cell, x, y })
            }
            CellDosePhase::Dose1Done => {
                self.cells.insert(cell, CellDosePhase::Dose2InFlight);
                self.samples.clear();
                self.last_trigger_at = Some(now);
                Some(DoseEscalation::Dose2Boost { cell, x, y })
            }
            CellDosePhase::Dose2Done { finished_at }
                if now.saturating_duration_since(finished_at)
                    >= Duration::from_millis(DOSE2_COOLDOWN_MS) =>
            {
                self.cells.insert(cell, CellDosePhase::Dose2InFlight);
                self.samples.clear();
                self.last_trigger_at = Some(now);
                Some(DoseEscalation::Dose2Boost { cell, x, y })
            }
            CellDosePhase::Dose1InFlight
            | CellDosePhase::Dose2InFlight
            | CellDosePhase::Dose2Done { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shake_dose_stationary_and_single_aim_nudge_never_trigger() {
        let mut det = ShakeDoseDetector::new();
        let t0 = Instant::now();
        // Stationary tremor (+/- 2px)
        for i in 0..20 {
            let dx = if i % 2 == 0 { 2 } else { -2 };
            assert!(det.observe(300 + dx, 200, t0 + Duration::from_millis(i * 25)).is_none());
        }
        // Single reversal (aiming between two adjacent buttons: right 28px then left 24px -> only 1 reversal!)
        let pts = [(300, 200), (315, 200), (328, 200), (316, 200), (304, 200)];
        for (i, (x, y)) in pts.into_iter().enumerate() {
            assert!(
                det.observe(x, y, t0 + Duration::from_millis(600 + i as u64 * 40))
                    .is_none(),
                "1 reversal aiming adjustment must NOT trigger shake wake"
            );
        }
    }

    #[test]
    fn shake_dose_two_reversals_wakes_dose1_then_continued_shake_escalates_dose2() {
        let mut det = ShakeDoseDetector::new();
        let t0 = Instant::now();
        // Shake 1: Right -> Left (rev 1) -> Right (rev 2) within 300ms
        let shake1 = [
            (400, 200),
            (422, 200),
            (440, 202),
            (418, 201),
            (395, 200),
            (420, 200),
            (442, 200),
        ];
        let mut got1 = None;
        for (i, (x, y)) in shake1.into_iter().enumerate() {
            if let Some(ev) = det.observe(x, y, t0 + Duration::from_millis(i as u64 * 40)) {
                got1 = Some(ev);
                break;
            }
        }
        let cell = match got1 {
            Some(DoseEscalation::Dose1Wake { cell, .. }) => cell,
            other => panic!("expected Dose1Wake, got {other:?}"),
        };

        // Shaking WHILE Dose 1 is still in-flight must NOT double-trigger
        let mut dup = None;
        for (i, (x, y)) in shake1.into_iter().enumerate() {
            if let Some(ev) = det.observe(x, y, t0 + Duration::from_millis(400 + i as u64 * 35)) {
                dup = Some(ev);
            }
        }
        assert!(dup.is_none(), "in-flight Dose 1 must suppress duplicate shakes");

        // Dose 1 completes -> user keeps shaking -> escalates to Dose 2!
        det.mark_dose1_complete(cell, t0 + Duration::from_millis(800));
        let mut got2 = None;
        for (i, (x, y)) in shake1.into_iter().enumerate() {
            if let Some(ev) = det.observe(x, y, t0 + Duration::from_millis(1050 + i as u64 * 40)) {
                got2 = Some(ev);
                break;
            }
        }
        assert!(
            matches!(got2, Some(DoseEscalation::Dose2Boost { .. })),
            "continued shake after Dose 1 completion must escalate to Dose2Boost, got {got2:?}"
        );
    }

    #[test]
    fn shake_dose_revert_prevents_deadlock_on_inflight_contention() {
        let mut det = ShakeDoseDetector::new();
        let t0 = Instant::now();
        let shake = [
            (400, 200),
            (422, 200),
            (440, 202),
            (418, 201),
            (395, 200),
            (420, 200),
            (442, 200),
        ];
        let mut cell = None;
        for (i, (x, y)) in shake.into_iter().enumerate() {
            if let Some(DoseEscalation::Dose1Wake { cell: c, .. }) =
                det.observe(x, y, t0 + Duration::from_millis(i as u64 * 40))
            {
                cell = Some(c);
                break;
            }
        }
        let cell = cell.expect("first shake must trigger Dose1Wake");
        // Simulate global dose_inflight lock contention -> revert!
        det.revert_dose_inflight(cell);
        // Subsequent shake after 300ms MUST trigger Dose1Wake again (not deadlocked!)
        let mut retry = None;
        for (i, (x, y)) in shake.into_iter().enumerate() {
            if let Some(ev) = det.observe(x, y, t0 + Duration::from_millis(550 + i as u64 * 40)) {
                retry = Some(ev);
                break;
            }
        }
        assert!(
            matches!(retry, Some(DoseEscalation::Dose1Wake { .. })),
            "reverted cell must wake again without deadlock, got {retry:?}"
        );
    }
}
