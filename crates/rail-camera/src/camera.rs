//! Camera mode component: TopDown <-> FirstPerson with a smooth blend.
//!
//! Both poses are computed every frame from the same subject state (a handful
//! of flops), then lerped: eye, target and FOV, eased over `blend_time`
//! (default 0.4 s). Toggling only flips the target mode, so the switch costs
//! nothing and can be reversed mid-blend without a pop. The world, physics
//! and renderer are untouched; only the camera and the input mapping differ.

use rail_math::{lerp, smoothstep, Mat4, Vec2, Vec3, Vec4};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMode {
    TopDown,
    FirstPerson,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CamPose {
    pub eye: Vec3,
    pub target: Vec3,
    /// Vertical field of view, radians.
    pub fov: f32,
}

impl CamPose {
    pub fn lerp(a: &CamPose, b: &CamPose, t: f32) -> CamPose {
        CamPose { eye: a.eye.lerp(b.eye, t), target: a.target.lerp(b.target, t), fov: lerp(a.fov, b.fov, t) }
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye, self.target, Vec3::Y)
    }

    pub fn proj(&self, aspect: f32, near: f32, far: f32) -> Mat4 {
        Mat4::perspective_rh(self.fov, aspect, near, far)
    }

    pub fn forward(&self) -> Vec3 {
        (self.target - self.eye).normalize_or_zero()
    }
}

/// Per-mode tunables.
#[derive(Clone, Copy, Debug)]
pub struct CameraSettings {
    pub blend_time: f32,
    pub td_height: f32,
    /// Top-down camera sits this far "south" (+Z) of the subject, looking down at an angle.
    pub td_back: f32,
    pub td_fov: f32,
    /// How far the top-down view leans toward the aim point (0..1).
    pub td_lookahead: f32,
    pub fp_fov: f32,
    pub eye_height: f32,
    pub max_pitch: f32,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            blend_time: 0.4,
            td_height: 19.0,
            td_back: 8.0,
            td_fov: 50f32.to_radians(),
            td_lookahead: 0.25,
            fp_fov: 75f32.to_radians(),
            eye_height: 1.6,
            max_pitch: 85f32.to_radians(),
        }
    }
}

/// The camera mode component.
#[derive(Clone, Copy, Debug)]
pub struct CameraRig {
    pub mode: CameraMode,
    pub settings: CameraSettings,
    /// 0 = fully top-down, 1 = fully first-person.
    blend: f32,
    /// Shared facing (radians, 0 = looking toward -Z). Top-down aim and first-person yaw
    /// are the same value, so the view stays continuous across a switch.
    pub yaw: f32,
    /// First-person pitch (radians, + = up).
    pub pitch: f32,
}

impl CameraRig {
    pub fn new(mode: CameraMode) -> Self {
        Self {
            mode,
            settings: CameraSettings::default(),
            blend: if mode == CameraMode::FirstPerson { 1.0 } else { 0.0 },
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    /// Flip mode. O(1); safe to call mid-blend (it just reverses).
    pub fn toggle(&mut self) {
        self.mode = match self.mode {
            CameraMode::TopDown => CameraMode::FirstPerson,
            CameraMode::FirstPerson => CameraMode::TopDown,
        };
        if self.mode == CameraMode::FirstPerson {
            // Enter first-person looking level along the current facing.
            self.pitch = 0.0;
        }
    }

    /// Advance the blend.
    pub fn update(&mut self, dt: f32) {
        let target = if self.mode == CameraMode::FirstPerson { 1.0 } else { 0.0 };
        let step = dt / self.settings.blend_time.max(1e-3);
        self.blend = if self.blend < target { (self.blend + step).min(target) } else { (self.blend - step).max(target) };
    }

    /// Raw blend factor (0 top-down .. 1 first-person).
    pub fn blend(&self) -> f32 {
        self.blend
    }

    /// Eased blend factor.
    pub fn eased(&self) -> f32 {
        smoothstep(self.blend)
    }

    pub fn is_blending(&self) -> bool {
        self.blend > 0.0 && self.blend < 1.0
    }

    /// Unit facing vector on the XZ plane.
    pub fn facing(&self) -> Vec3 {
        Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos())
    }

    /// First-person look direction (yaw + pitch).
    pub fn look_dir(&self) -> Vec3 {
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(-self.yaw.sin() * cp, sp, -self.yaw.cos() * cp)
    }

    pub fn add_look(&mut self, dyaw: f32, dpitch: f32) {
        self.yaw = (self.yaw + dyaw) % rail_math::TAU;
        let m = self.settings.max_pitch;
        self.pitch = (self.pitch + dpitch).clamp(-m, m);
    }

    pub fn top_down_pose(&self, subject: Vec3, aim_point: Vec3) -> CamPose {
        let s = &self.settings;
        let look = subject + (aim_point - subject) * s.td_lookahead;
        let target = Vec3::new(look.x, subject.y + 0.5, look.z);
        CamPose { eye: target + Vec3::new(0.0, s.td_height, s.td_back), target, fov: s.td_fov }
    }

    pub fn first_person_pose(&self, subject: Vec3) -> CamPose {
        let eye = subject + Vec3::new(0.0, self.settings.eye_height, 0.0);
        CamPose { eye, target: eye + self.look_dir(), fov: self.settings.fp_fov }
    }

    /// The camera pose this frame. `subject` is the followed character's feet position.
    pub fn pose(&self, subject: Vec3, aim_point: Vec3) -> CamPose {
        let t = self.eased();
        if t <= 0.0 {
            return self.top_down_pose(subject, aim_point);
        }
        if t >= 1.0 {
            return self.first_person_pose(subject);
        }
        CamPose::lerp(&self.top_down_pose(subject, aim_point), &self.first_person_pose(subject), t)
    }

    /// Top-down limited vision cone, faded out as the camera blends to first-person.
    /// `None` = full vision. Feed it to the renderer's visibility mask.
    pub fn vision(&self, subject: Vec3, cone: &VisionCone) -> Option<ConeMask> {
        let t = self.eased();
        if t >= 0.999 {
            return None;
        }
        let f = self.facing();
        Some(ConeMask {
            origin: subject.xz(),
            dir: Vec2::new(f.x, f.z),
            cos_half_angle: cone.half_angle.cos(),
            range: cone.range,
            near_radius: cone.near_radius,
            dim: lerp(cone.dim, 1.0, t),
        })
    }
}

/// Renderer-agnostic view-cone mask (world XZ). Same fields as the software
/// rasterizer's `VisibilityMask`; other backends can implement it in a shader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConeMask {
    pub origin: Vec2,
    pub dir: Vec2,
    pub cos_half_angle: f32,
    pub range: f32,
    pub near_radius: f32,
    /// Brightness outside the cone (0..1).
    pub dim: f32,
}

/// Gameplay description of top-down vision (also used for AI visibility).
#[derive(Clone, Copy, Debug)]
pub struct VisionCone {
    pub half_angle: f32,
    pub range: f32,
    pub near_radius: f32,
    pub dim: f32,
}

impl Default for VisionCone {
    fn default() -> Self {
        Self { half_angle: 50f32.to_radians(), range: 22.0, near_radius: 2.5, dim: 0.28 }
    }
}

impl VisionCone {
    /// Is `p` inside the cone from `origin` facing `dir` (XZ only)?
    pub fn contains(&self, origin: Vec3, dir: Vec3, p: Vec3) -> bool {
        let d = Vec3::new(p.x - origin.x, 0.0, p.z - origin.z);
        let l = d.length();
        if l <= self.near_radius {
            return true;
        }
        l <= self.range && d.dot(dir) >= self.half_angle.cos() * l
    }
}

/// Unproject a cursor (0..1 over the image) to a world ray.
pub fn cursor_ray(view: &Mat4, proj: &Mat4, mx: f32, my: f32) -> (Vec3, Vec3) {
    let inv = (*proj * *view).inverse();
    let nx = mx * 2.0 - 1.0;
    let ny = 1.0 - my * 2.0;
    let a = inv.mul_vec4(Vec4::new(nx, ny, 0.0, 1.0));
    let b = inv.mul_vec4(Vec4::new(nx, ny, 1.0, 1.0));
    let a = a.xyz() / a.w;
    let b = b.xyz() / b.w;
    (a, (b - a).normalize_or_zero())
}

/// Intersect a ray with the horizontal plane `y = h`.
pub fn ray_plane_y(o: Vec3, d: Vec3, h: f32) -> Option<Vec3> {
    if d.y.abs() < 1e-5 {
        return None;
    }
    let t = (h - o.y) / d.y;
    if t < 0.0 {
        None
    } else {
        Some(o + d * t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_takes_blend_time() {
        let mut c = CameraRig::new(CameraMode::TopDown);
        c.toggle();
        let dt = 1.0 / 60.0;
        let mut frames = 0;
        while c.blend() < 1.0 {
            c.update(dt);
            frames += 1;
            assert!(frames < 100);
        }
        // 0.4 s at 60 Hz = 24 frames.
        assert!((23..=25).contains(&frames), "{frames}");
    }

    #[test]
    fn endpoints_match_pure_poses() {
        let mut c = CameraRig::new(CameraMode::TopDown);
        let p = Vec3::new(3.0, 0.0, -2.0);
        assert_eq!(c.pose(p, p), c.top_down_pose(p, p));
        c.toggle();
        for _ in 0..30 {
            c.update(1.0 / 60.0);
        }
        assert_eq!(c.pose(p, p), c.first_person_pose(p));
        assert!(c.vision(p, &VisionCone::default()).is_none());
    }

    #[test]
    fn reversal_mid_blend_is_continuous() {
        let mut c = CameraRig::new(CameraMode::TopDown);
        let p = Vec3::ZERO;
        c.toggle();
        for _ in 0..10 {
            c.update(1.0 / 60.0);
        }
        let before = c.pose(p, p);
        c.toggle();
        let after = c.pose(p, p);
        assert_eq!(before, after, "toggle itself must not move the camera");
        c.update(1.0 / 60.0);
        let next = c.pose(p, p);
        assert!((next.eye - after.eye).length() < 2.0, "one frame of blend motion only");
    }

    #[test]
    fn fov_and_eye_interpolate_monotonically() {
        let mut c = CameraRig::new(CameraMode::TopDown);
        c.toggle();
        let p = Vec3::ZERO;
        let mut last = c.pose(p, p);
        for _ in 0..24 {
            c.update(1.0 / 60.0);
            let cur = c.pose(p, p);
            assert!(cur.fov >= last.fov - 1e-6);
            assert!(cur.eye.y <= last.eye.y + 1e-6);
            last = cur;
        }
    }

    #[test]
    fn cursor_ray_hits_ground_under_center() {
        let c = CameraRig::new(CameraMode::TopDown);
        let pose = c.top_down_pose(Vec3::ZERO, Vec3::ZERO);
        let (o, d) = cursor_ray(&pose.view(), &pose.proj(16.0 / 9.0, 0.05, 100.0), 0.5, 0.5);
        let hit = ray_plane_y(o, d, 0.5).unwrap();
        assert!(hit.x.abs() < 1e-3 && hit.z.abs() < 1e-2, "{hit:?}");
    }

    #[test]
    fn vision_cone_contains() {
        let v = VisionCone::default();
        let o = Vec3::ZERO;
        let f = Vec3::new(0.0, 0.0, -1.0);
        assert!(v.contains(o, f, Vec3::new(0.0, 0.0, -10.0)));
        assert!(!v.contains(o, f, Vec3::new(0.0, 0.0, 10.0)));
        assert!(v.contains(o, f, Vec3::new(0.0, 0.0, 1.0)), "near radius");
    }
}
