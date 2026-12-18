//! Rotation shown in the Inspector as Euler angles in degrees, in Godot's
//! order (YXZ: yaw, then pitch, then roll).

use rail_math::{Quat, Vec3};

/// Euler angles (radians, x = pitch, y = yaw, z = roll) from a rotation.
pub fn to_euler(q: Quat) -> Vec3 {
    let cx = q.rotate(Vec3::X);
    let cy = q.rotate(Vec3::Y);
    let cz = q.rotate(Vec3::Z);
    // m[row][col], column j = image of axis j.
    let m12 = cz.y;
    if m12.abs() < 0.99999 {
        Vec3::new((-m12).asin(), cz.x.atan2(cz.z), cx.y.atan2(cy.y))
    } else {
        let x = if m12 < 0.0 { core::f32::consts::FRAC_PI_2 } else { -core::f32::consts::FRAC_PI_2 };
        Vec3::new(x, (-cx.z).atan2(cx.x), 0.0)
    }
}

/// Rotation from Euler angles (radians, YXZ order).
pub fn from_euler(e: Vec3) -> Quat {
    let qy = Quat::from_axis_angle(Vec3::Y, e.y);
    let qx = Quat::from_axis_angle(Vec3::X, e.x);
    let qz = Quat::from_axis_angle(Vec3::Z, e.z);
    (qy * qx * qz).normalize()
}

pub fn to_degrees(e: Vec3) -> Vec3 {
    e * (180.0 / core::f32::consts::PI)
}

pub fn to_radians(e: Vec3) -> Vec3 {
    e * (core::f32::consts::PI / 180.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-3
    }

    #[test]
    fn round_trips_and_matches_axis_rotations() {
        for e in [Vec3::new(0.3, -1.2, 0.5), Vec3::new(-0.9, 2.5, -2.0), Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0)] {
            let back = to_euler(from_euler(e));
            assert!(close(back, e), "{e:?} -> {back:?}");
        }
        // Yaw alone is a rotation about Y.
        let q = from_euler(Vec3::new(0.0, 0.7, 0.0));
        assert!(close(q.rotate(Vec3::Z), Quat::from_axis_angle(Vec3::Y, 0.7).rotate(Vec3::Z)));
        // Degrees helpers.
        assert!(close(to_degrees(Vec3::new(core::f32::consts::PI, 0.0, 0.0)), Vec3::new(180.0, 0.0, 0.0)));
        assert!(close(to_radians(Vec3::new(90.0, 0.0, 0.0)), Vec3::new(core::f32::consts::FRAC_PI_2, 0.0, 0.0)));
        // Straight up/down (gimbal) still gives a rotation that matches.
        let q = from_euler(Vec3::new(core::f32::consts::FRAC_PI_2, 0.4, 0.0));
        let q2 = from_euler(to_euler(q));
        assert!(close(q.rotate(Vec3::X), q2.rotate(Vec3::X)) && close(q.rotate(Vec3::Y), q2.rotate(Vec3::Y)));
    }
}
