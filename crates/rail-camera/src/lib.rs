//! rail-camera: camera-mode component. Switchable camera modes (top-down,
//! first-person) with an eased blend of eye, target and FOV, plus the
//! per-mode mapping of movement/look input. Usable by any game.
#![forbid(unsafe_code)]

pub mod camera;
pub mod control;

pub use camera::{cursor_ray, ray_plane_y, CamPose, CameraMode, CameraRig, CameraSettings, ConeMask, VisionCone};
pub use control::{map_controls, ControlSettings, ViewIntent};
