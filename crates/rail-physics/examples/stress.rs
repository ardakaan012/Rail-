//! Worst-case physics budget: N tumbling props kept awake + 8 characters.
//! cargo run --release -p rail-physics --example stress
use rail_math::{Quat, Rng, Vec3};
use rail_physics::*;
use std::time::Instant;

fn main() {
    for &n in &[64usize, 128, 256] {
        let mut w = PhysicsWorld::new(n);
        w.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(40.0, 0.5, 40.0), 0);
        let mut rng = Rng::new(1);
        for _ in 0..60 {
            let p = Vec3::new(rng.range(-30.0, 30.0), 1.0, rng.range(-30.0, 30.0));
            w.add_box(p, Vec3::new(rng.range(0.3, 2.0), 1.0, rng.range(0.3, 2.0)), 0);
        }
        w.finalize_statics();
        let mut chars: Vec<CharacterController> =
            (0..8).map(|i| CharacterController::new(Vec3::new(i as f32 * 2.0 - 8.0, 0.0, 0.0), MoveSettings::default())).collect();
        let spawn = |w: &mut PhysicsWorld, rng: &mut Rng| {
            let d = PropDesc {
                pos: Vec3::new(rng.range(-6.0, 6.0), rng.range(2.0, 8.0), rng.range(-6.0, 6.0)),
                rot: Quat::from_axis_angle(rng.in_unit_sphere() + Vec3::Y, rng.range(0.0, 3.0)),
                half: Vec3::splat(rng.range(0.1, 0.3)),
                vel: rng.in_unit_sphere() * 4.0,
                ang_vel: rng.in_unit_sphere() * 8.0,
                ..Default::default()
            };
            w.spawn_prop(&d, true);
        };
        for _ in 0..n {
            spawn(&mut w, &mut rng);
        }
        let dt = 1.0 / 60.0;
        let steps = 600;
        let mut worst = 0.0f64;
        let t = Instant::now();
        for s in 0..steps {
            let t0 = Instant::now();
            // Keep everything awake: re-kick sleeping props.
            if s % 30 == 0 {
                for i in 0..n as u32 {
                    w.push_prop(i, Vec3::new(0.0, 3.0, 0.0), rng.in_unit_sphere() * 3.0);
                }
            }
            for (i, c) in chars.iter_mut().enumerate() {
                let a = s as f32 * 0.02 + i as f32;
                c.step(&mut w, &MoveInput { wish_dir: Vec3::new(a.cos(), 0.0, a.sin()), ..Default::default() }, dt);
            }
            w.step(dt);
            worst = worst.max(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let avg = t.elapsed().as_secs_f64() * 1000.0 / steps as f64;
        println!(
            "props {n:>3} + 8 characters: {avg:.3} ms/step avg, {worst:.3} ms worst  (awake {}, contacts {})",
            w.stats.props_awake, w.stats.prop_contacts
        );
    }
}
