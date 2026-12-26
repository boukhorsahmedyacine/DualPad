/// Apply a scaled radial deadzone to a signed 16-bit analog stick axis pair.
///
/// Maps inputs within the radial deadzone circle to `(0, 0)` and linearly rescales
/// inputs outside the circle from `[dz, 1.0]` to `[0.0, 1.0]` while preserving angle.
/// Signed extremes including `-32768` are normalized safely without overflow.
pub fn apply_radial_deadzone(x: i16, y: i16, dz_frac: f32) -> (i16, i16) {
    let dz = (dz_frac as f64).clamp(0.0, 0.45);
    let nx = (x as f64 / 32767.0).clamp(-1.0, 1.0);
    let ny = (y as f64 / 32767.0).clamp(-1.0, 1.0);

    let mag = nx.hypot(ny);
    if mag <= dz || mag == 0.0 {
        return (0, 0);
    }

    if dz == 0.0 {
        return (
            (nx * 32767.0).round().clamp(-32767.0, 32767.0) as i16,
            (ny * 32767.0).round().clamp(-32767.0, 32767.0) as i16,
        );
    }

    let clamped_mag = mag.min(1.0);
    let scaled_mag = ((clamped_mag - dz) / (1.0 - dz)).clamp(0.0, 1.0);
    let dir_x = nx / mag;
    let dir_y = ny / mag;

    let out_x = (dir_x * scaled_mag * 32767.0)
        .round()
        .clamp(-32767.0, 32767.0) as i16;
    let out_y = (dir_y * scaled_mag * 32767.0)
        .round()
        .clamp(-32767.0, 32767.0) as i16;
    (out_x, out_y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_and_inside_deadzone_zero_out() {
        assert_eq!(apply_radial_deadzone(0, 0, 0.12), (0, 0));
        assert_eq!(apply_radial_deadzone(1000, -1000, 0.12), (0, 0));
        // Just inside 12% of 32767 (~3932)
        assert_eq!(apply_radial_deadzone(3900, 0, 0.12), (0, 0));
    }

    #[test]
    fn boundary_transitions_smoothly_without_jump() {
        let dz = 0.20f32;
        let boundary = (0.20 * 32767.0) as i16;
        assert_eq!(apply_radial_deadzone(boundary, 0, dz), (0, 0));

        // Just past boundary should be very small, NOT jump to ~6553
        let (ox, oy) = apply_radial_deadzone(boundary + 200, 0, dz);
        assert!(ox > 0 && ox < 500, "expected smooth ramp, got ox={ox}");
        assert_eq!(oy, 0);
    }

    #[test]
    fn signed_extremes_and_full_range() {
        assert_eq!(apply_radial_deadzone(32767, 0, 0.15), (32767, 0));
        assert_eq!(apply_radial_deadzone(-32767, 0, 0.15), (-32767, 0));
        assert_eq!(apply_radial_deadzone(-32768, 0, 0.15), (-32767, 0));
        assert_eq!(apply_radial_deadzone(0, -32768, 0.25), (0, -32767));
        assert_eq!(apply_radial_deadzone(0, 32767, 0.0), (0, 32767));
    }

    #[test]
    fn diagonal_and_circular_sweep_preserve_angle_and_radius() {
        let dz = 0.15f32;
        let diag = (0.7 * 32767.0) as i16;
        let (ox, oy) = apply_radial_deadzone(diag, -diag, dz);
        assert_eq!(ox, -oy);
        assert!(ox > 20000);

        // Radius 0.5 circle should produce constant scaled magnitude across angles
        let mut mags = Vec::new();
        for deg in (0..360).step_by(30) {
            let rad = (deg as f64).to_radians();
            let x = (rad.cos() * 0.5 * 32767.0).round() as i16;
            let y = (rad.sin() * 0.5 * 32767.0).round() as i16;
            let (rx, ry) = apply_radial_deadzone(x, y, dz);
            mags.push((rx as f64).hypot(ry as f64));
        }
        let min = mags.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = mags.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            max - min < 5.0,
            "expected radial isotropy, spread={}",
            max - min
        );
    }

    #[test]
    fn independent_deadzones_and_clamping() {
        // High deadzone clamps at 0.45
        let (a, _) = apply_radial_deadzone(12000, 0, 0.90);
        assert_eq!(a, 0);
        let (b, _) = apply_radial_deadzone(12000, 0, 0.05);
        assert!(b > 10000);
        // Negative deadzone clamps at 0.0
        let (c, _) = apply_radial_deadzone(1000, 0, -0.5);
        assert_eq!(c, 1000);
    }
}
