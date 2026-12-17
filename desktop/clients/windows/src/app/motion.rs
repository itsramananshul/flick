//! Motion: a damped spring and the cursor's flight path. OS-neutral.

/// A critically-or-under-damped spring toward `target`.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    stiffness: f32,
    damping: f32,
}

impl Spring {
    /// `damping` is the ratio (1 = no overshoot).
    pub fn new(value: f32, stiffness: f32, damping: f32) -> Self {
        Self { value, velocity: 0., target: value, stiffness, damping }
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.001 && self.velocity.abs() < 0.01
    }

    /// Advance by `dt` seconds (sub-stepped, so a stalled frame stays stable).
    pub fn step(&mut self, dt: f32) {
        let c = 2. * self.damping * self.stiffness.sqrt();
        let mut left = dt.min(0.1);
        while left > 0. {
            let h = left.min(1. / 240.);
            let a = -self.stiffness * (self.value - self.target) - c * self.velocity;
            self.velocity += a * h;
            self.value += self.velocity * h;
            left -= h;
        }
        if self.settled() {
            self.value = self.target;
            self.velocity = 0.;
        }
    }

}

pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t < 0.5 { 4. * t * t * t } else { 1. - (-2. * t + 2.).powi(3) / 2. }
}

pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

/// The cursor's flight (brand/DESIGN.md), in any one unit: a quadratic
/// curve from `a` to `b` whose control point is the midpoint pushed
/// `min(distance * 0.14, max_bow)` perpendicular to the path, to the upward
/// side (to the right for a straight drop). `t` is the eased progress.
pub fn arc(a: (f32, f32), b: (f32, f32), max_bow: f32, t: f32) -> (f32, f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1. {
        return b;
    }
    // The two normals; take the one pointing up the screen (y smaller),
    // or right when the path is vertical.
    let (mut nx, mut ny) = (-dy / len, dx / len);
    if ny > 1e-4 || (ny.abs() <= 1e-4 && nx < 0.) {
        nx = -nx;
        ny = -ny;
    }
    let bow = (len * 0.14).min(max_bow);
    let c = (a.0 + dx / 2. + nx * bow, a.1 + dy / 2. + ny * bow);
    let u = 1. - t;
    (u * u * a.0 + 2. * u * t * c.0 + t * t * b.0, u * u * a.1 + 2. * u * t * c.1 + t * t * b.1)
}

/// Seconds for a flight of `distance` DIPs at `speed` (Slow 0.65, Normal 1,
/// Fast 1.6): clamp(distance / 900, 0.45, 1.1) / speed.
pub fn flight_time(distance: f32, speed: f32) -> f32 {
    (distance / 900.).clamp(0.45, 1.1) / speed.max(0.1)
}

/// The cursor's scale `u` (0..1) of the way: 1 + 0.10 sin(pi u).
pub fn flight_scale(u: f32) -> f32 {
    1. + 0.10 * (std::f32::consts::PI * u.clamp(0., 1.)).sin()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_reaches_its_target_and_rests() {
        let mut s = Spring::new(0., 420., 0.82);
        s.target = 1.;
        let mut peak: f32 = 0.;
        for _ in 0..120 {
            s.step(1. / 60.);
            peak = peak.max(s.value);
        }
        assert_eq!(s.value, 1.);
        assert!(s.settled());
        assert!(peak > 1. && peak < 1.05, "a little overshoot, not a wobble: {peak}");
    }

    #[test]
    fn a_long_frame_does_not_explode() {
        let mut s = Spring::new(0., 420., 0.82);
        s.target = 1.;
        s.step(5.);
        assert!(s.value.is_finite() && s.value < 2.);
    }

    #[test]
    fn the_arc_starts_and_ends_on_its_points_and_bows_upward() {
        let (a, b) = ((100., 20.), (900., 700.));
        assert_eq!(arc(a, b, 70., 0.), a);
        let end = arc(a, b, 70., 1.);
        assert!((end.0 - b.0).abs() < 0.01 && (end.1 - b.1).abs() < 0.01);
        let mid = arc(a, b, 70., 0.5);
        let straight = ((a.0 + b.0) / 2., (a.1 + b.1) / 2.);
        let off = ((mid.0 - straight.0).powi(2) + (mid.1 - straight.1).powi(2)).sqrt();
        assert!(off > 20. && off <= 70., "bows off the line, at most 70: {off}");
        assert!(mid.1 < straight.1, "to the upward side");
        // A straight drop bows to the right.
        let drop = arc((500., 0.), (500., 600.), 70., 0.5);
        assert!(drop.0 > 500.);
        assert_eq!(arc(a, a, 70., 0.3), a);
    }

    #[test]
    fn flights_take_the_spec_time_and_swell_mid_way() {
        assert_eq!(flight_time(100., 1.), 0.45);
        assert_eq!(flight_time(5000., 1.), 1.1);
        assert!((flight_time(900., 1.6) - 1. / 1.6).abs() < 1e-6);
        assert_eq!(flight_scale(0.), 1.);
        assert!((flight_scale(0.5) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn easing_is_bounded() {
        assert_eq!(ease_in_out(-1.), 0.);
        assert_eq!(ease_in_out(2.), 1.);
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-6);
    }
}
