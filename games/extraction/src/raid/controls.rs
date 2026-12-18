//! Game-specific input: the raid's own actions (registered with the engine's
//! input map) and the shooter intent built on the engine's `ViewIntent`.

use rail_camera::ViewIntent;
use rail_input::{Action, ActionState, InputMap, Key};
use rail_math::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct GameActions {
    pub fire: Action,
    pub aim: Action,
    pub reload: Action,
    pub interact: Action,
}

impl GameActions {
    /// Register the raid actions with default PC bindings.
    pub fn register(map: &mut InputMap) -> Self {
        let fire = map.register("fire");
        let aim = map.register("aim");
        let reload = map.register("reload");
        let interact = map.register("interact");
        map.bind(fire, Key::MouseLeft).bind(fire, Key::F);
        map.bind(aim, Key::MouseRight);
        map.bind(reload, Key::R);
        map.bind(interact, Key::E);
        Self { fire, aim, reload, interact }
    }
}

impl Default for GameActions {
    fn default() -> Self {
        Self::register(&mut InputMap::default_pc())
    }
}

/// Everything the player wants this frame: engine view intent + raid buttons.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlayerIntent {
    pub move_dir: Vec3,
    pub jump: bool,
    pub crouch: bool,
    pub sprint: bool,
    pub fire: bool,
    pub reload: bool,
    pub interact: bool,
    pub aim_origin: Vec3,
    pub aim_dir: Vec3,
    pub aim_spread: f32,
    pub aim_point: Vec3,
}

impl PlayerIntent {
    pub fn from_view(v: ViewIntent) -> Self {
        Self {
            move_dir: v.move_dir,
            jump: v.jump,
            crouch: v.crouch,
            sprint: v.sprint,
            aim_origin: v.aim_origin,
            aim_dir: v.aim_dir,
            aim_spread: v.aim_spread,
            aim_point: v.aim_point,
            ..Default::default()
        }
    }

    pub fn with_buttons(mut self, act: &ActionState, ga: &GameActions) -> Self {
        self.fire = act.held(ga.fire);
        self.reload = act.held(ga.reload);
        self.interact = act.held(ga.interact);
        self
    }
}
