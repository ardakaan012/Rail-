//! Per-camera-mode input mapping. Same actions in, same `ViewIntent` out;
//! only the interpretation changes with the camera mode.
//!
//! - TopDown: movement in world space (screen-up = north), the cursor (or
//!   turn keys) sets facing, the aim ray is horizontal and imprecise.
//! - FirstPerson: movement relative to view yaw, mouse looks, the aim ray is
//!   exactly the view ray (zero spread).
//!
//! Game-specific buttons are registered and read by the game itself.

use crate::camera::{cursor_ray, ray_plane_y, CameraMode, CameraRig};
use rail_input::{Action, ActionState};
use rail_math::{Mat4, Vec3};

/// What the controlled character wants this frame, in world space.
#[derive(Clone, Copy, Debug, Default)]
pub struct ViewIntent {
    /// World-space XZ wish direction, length <= 1.
    pub move_dir: Vec3,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
    /// Aim ray of the current mode.
    pub aim_origin: Vec3,
    pub aim_dir: Vec3,
    /// Aim precision of the current mode: cone half-angle (radians).
    pub aim_spread: f32,
    /// Ground point the top-down camera leans toward.
    pub aim_point: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct ControlSettings {
    /// Radians per output pixel of mouse motion.
    pub mouse_sens: f32,
    /// Radians per second for keyboard turning.
    pub key_turn: f32,
    pub td_spread: f32,
    pub td_move_spread: f32,
    pub fp_spread: f32,
    pub chest_height: f32,
}

impl Default for ControlSettings {
    fn default() -> Self {
        Self {
            mouse_sens: 0.0045,
            key_turn: 2.6,
            td_spread: 2.5f32.to_radians(),
            td_move_spread: 3.0f32.to_radians(),
            fp_spread: 0.0,
            chest_height: 1.3,
        }
    }
}

/// Map this frame's actions to a view intent, updating camera yaw/pitch.
/// `view`/`proj` are last frame's camera matrices (for cursor picking).
pub fn map_controls(
    rig: &mut CameraRig,
    act: &ActionState,
    subject: Vec3,
    view: &Mat4,
    proj: &Mat4,
    dt: f32,
    cs: &ControlSettings,
) -> ViewIntent {
    let axis = |pos: Action, neg: Action| (act.held(pos) as i32 - act.held(neg) as i32) as f32;
    let fwd_in = axis(Action::MOVE_FORWARD, Action::MOVE_BACK);
    let right_in = axis(Action::MOVE_RIGHT, Action::MOVE_LEFT);
    let turn = axis(Action::TURN_LEFT, Action::TURN_RIGHT);
    let look = axis(Action::LOOK_UP, Action::LOOK_DOWN);

    let mut it = ViewIntent {
        jump: act.held(Action::JUMP),
        crouch: act.held(Action::CROUCH),
        sprint: act.held(Action::SPRINT),
        ..Default::default()
    };
    let chest = subject + Vec3::new(0.0, cs.chest_height, 0.0);

    match rig.mode {
        CameraMode::TopDown => {
            it.move_dir = Vec3::new(right_in, 0.0, -fwd_in).normalize_or_zero();
            rig.add_look(turn * cs.key_turn * dt, 0.0);
            let mouse_moved = act.mouse_dx != 0.0 || act.mouse_dy != 0.0;
            if mouse_moved {
                let (o, d) = cursor_ray(view, proj, act.mouse_x, act.mouse_y);
                if let Some(hit) = ray_plane_y(o, d, chest.y) {
                    let to = hit - chest;
                    if to.xz().length() > 0.3 {
                        rig.yaw = (-to.x).atan2(-to.z);
                    }
                }
            }
            let f = rig.facing();
            it.aim_origin = chest;
            it.aim_dir = f;
            let moving = it.move_dir.length_sq() > 0.0;
            it.aim_spread = cs.td_spread + if moving { cs.td_move_spread } else { 0.0 };
            it.aim_point = subject + f * 6.0;
        }
        CameraMode::FirstPerson => {
            rig.add_look(
                -act.mouse_dx * cs.mouse_sens + turn * cs.key_turn * dt,
                -act.mouse_dy * cs.mouse_sens + look * cs.key_turn * 0.6 * dt,
            );
            let f = rig.facing();
            let r = Vec3::new(-f.z, 0.0, f.x);
            it.move_dir = (f * fwd_in + r * right_in).normalize_or_zero();
            it.aim_origin = subject + Vec3::new(0.0, rig.settings.eye_height, 0.0);
            it.aim_dir = rig.look_dir();
            it.aim_spread = cs.fp_spread;
            it.aim_point = subject + f * 6.0;
        }
    }
    it
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_input::{InputMap, Key, RawInput};

    fn intent(rig: &mut CameraRig, keys: &[Key]) -> ViewIntent {
        let map = InputMap::default_pc();
        let mut raw = RawInput::default();
        for &k in keys {
            raw.set(k, true);
        }
        let mut st = ActionState::default();
        st.update(&map, &raw);
        let pose = rig.pose(Vec3::ZERO, Vec3::ZERO);
        map_controls(rig, &st, Vec3::ZERO, &pose.view(), &pose.proj(1.6, 0.05, 100.0), 1.0 / 60.0, &ControlSettings::default())
    }

    #[test]
    fn w_is_north_in_top_down_and_forward_in_fps() {
        let mut rig = CameraRig::new(CameraMode::TopDown);
        rig.yaw = 1.0; // facing doesn't matter top-down
        let it = intent(&mut rig, &[Key::W]);
        assert!((it.move_dir - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
        assert!(it.aim_spread > 0.0);

        let mut rig = CameraRig::new(CameraMode::FirstPerson);
        rig.yaw = rail_math::PI * 0.5; // facing -X
        let it = intent(&mut rig, &[Key::W]);
        assert!((it.move_dir - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-5);
        assert_eq!(it.aim_spread, 0.0);
        let it = intent(&mut rig, &[Key::D]);
        assert!((it.move_dir - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5, "{:?}", it.move_dir);
    }
}
