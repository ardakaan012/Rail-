//! Scene -> renderer: collect visible mesh instances into a draw list and
//! find the current camera. Backend-neutral (uses `rail-render` types only).

use crate::tree::{NodeKind, SceneTree};
use rail_math::Mat4;
use rail_math::Vec3;
use rail_render::{DrawList, MeshStore, Sprite, SpriteList, TextureHandle};

/// Append a draw command for every mesh instance visible in the tree.
/// Call after `update_transforms`. Returns how many were added.
pub fn collect_draws(tree: &SceneTree, list: &mut DrawList) -> usize {
    let mut n = 0;
    for &id in tree.ordered() {
        let Some(node) = tree.get(id) else { continue };
        if let NodeKind::MeshInstance { mesh, tint, shading } = node.kind {
            if node.visible_in_tree() {
                list.mesh(mesh, *node.global(), tint, shading);
                n += 1;
            }
        }
    }
    n
}

/// Like `collect_draws`, but picks LOD levels by distance from `eye` and
/// skips meshes past their cull distance. Returns (drawn, culled).
pub fn collect_draws_lod(tree: &SceneTree, meshes: &MeshStore, eye: Vec3, list: &mut DrawList) -> (usize, usize) {
    let (mut drawn, mut culled) = (0, 0);
    for &id in tree.ordered() {
        let Some(node) = tree.get(id) else { continue };
        if let NodeKind::MeshInstance { mesh, tint, shading } = node.kind {
            if !node.visible_in_tree() {
                continue;
            }
            let g = node.global();
            let pos = g.transform_point(Vec3::ZERO);
            match meshes.select_lod(mesh, (pos - eye).length()) {
                Some(m) => {
                    list.mesh(m, *g, tint, shading);
                    drawn += 1;
                }
                None => culled += 1,
            }
        }
    }
    (drawn, culled)
}

/// Append a sprite for every visible `Sprite2D` node, using its global 2D
/// transform (XY plane: position, Z rotation, XY scale). Layer = z position.
pub fn collect_sprites(tree: &SceneTree, list: &mut SpriteList) -> usize {
    let mut n = 0;
    for &id in tree.ordered() {
        let Some(node) = tree.get(id) else { continue };
        if let NodeKind::Sprite2D { texture, size, color } = node.kind {
            if !node.visible_in_tree() {
                continue;
            }
            let g = node.global();
            let p = g.transform_point(Vec3::ZERO);
            let ax = g.cols[0].xyz();
            let ay = g.cols[1].xyz();
            let rot = ax.y.atan2(ax.x);
            let size = rail_math::Vec2::new(size.x * ax.length(), size.y * ay.length());
            let c = ((255.0 * color.x.clamp(0.0, 1.0)) as u32) << 16 | ((255.0 * color.y.clamp(0.0, 1.0)) as u32) << 8 | (255.0 * color.z.clamp(0.0, 1.0)) as u32;
            let tex = if texture == u32::MAX { None } else { Some(TextureHandle(texture)) };
            list.push(Sprite { tex, src: [0; 4], pos: rail_math::Vec2::new(p.x, p.y), size, rot, color: 0xff00_0000 | c, layer: p.z as i16, flip_x: false });
            n += 1;
        }
    }
    n
}

#[derive(Clone, Copy, Debug)]
pub struct CameraView {
    pub view: Mat4,
    pub fov: f32,
    pub near: f32,
    pub far: f32,
}

impl CameraView {
    pub fn proj(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh(self.fov, aspect, self.near, self.far)
    }
}

/// The first camera node marked `current` (else the first camera).
pub fn current_camera(tree: &SceneTree) -> Option<CameraView> {
    let mut first = None;
    for &id in tree.ordered() {
        let Some(node) = tree.get(id) else { continue };
        if let NodeKind::Camera { fov, near, far, current } = node.kind {
            let cv = CameraView { view: node.global().inverse(), fov, near, far };
            if current {
                return Some(cv);
            }
            first = first.or(Some(cv));
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Transform;
    use rail_math::{Quat, Vec3};
    use rail_render::{MeshHandle, Shading};

    #[test]
    fn hidden_subtrees_are_not_drawn_and_camera_is_found() {
        let mut t = SceneTree::new(16);
        let r = t.root();
        let kind = NodeKind::MeshInstance { mesh: MeshHandle(0), tint: Vec3::ONE, shading: Shading::Flat };
        let g = t.add(r, "group", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        t.add(g, "m1", kind, Transform::IDENTITY).unwrap();
        t.add(r, "m2", kind, Transform::IDENTITY).unwrap();
        let cam_t = Transform::new(Vec3::new(0.0, 0.0, 5.0), Quat::IDENTITY, Vec3::ONE);
        t.add(r, "cam", NodeKind::Camera { fov: 1.0, near: 0.1, far: 50.0, current: true }, cam_t).unwrap();
        t.update_transforms();
        let mut list = DrawList::with_capacity(8);
        assert_eq!(collect_draws(&t, &mut list), 2);
        t.set_visible(g, false);
        t.update_transforms();
        list.clear();
        assert_eq!(collect_draws(&t, &mut list), 1);
        let mut store = MeshStore::new();
        let h = store.add(rail_render::Mesh::sphere(1.0, 12, 16, Vec3::ONE));
        store.build_lods(h, &[0.4, 0.9], &[10.0, 30.0], 60.0);
        assert!(store.get(store.select_lod(h, 20.0).unwrap()).unwrap().tri_count() < store.get(h).unwrap().tri_count());
        assert_eq!(store.select_lod(h, 5.0), Some(h));
        assert_eq!(store.select_lod(h, 70.0), None);
        let cv = current_camera(&t).unwrap();
        let p = cv.view.transform_point(Vec3::ZERO);
        assert!((p - Vec3::new(0.0, 0.0, -5.0)).length() < 1e-4, "{p:?}");
    }
}
