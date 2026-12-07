//! 21: Definitions at their edges. Two modules that take each other's types (their types share one file, so neither
//! module file requires the other, which luau-lsp would refuse), one of which also takes a type of a module that is
//! required by the name the shared file would have (`@shared/types`, `shared_types`), a dotted name
//! (`@demo/shout.v2`, whose file keeps the dot) with a parameter named `error`, and globals that name a module's type
//! (the globals file defines it, so it reads on its own). `@demo/shared_types_` is in no cycle and takes types of
//! `@shared/types` and of a module named `module`: its table keeps its name, which a shared file it never requires
//! would have, and so `module` stays the module it requires.

#[mlua_ir::module("@demo/ping")]
pub mod ping {
    use mlua_ir::Shape;
    use serde::{Deserialize, Serialize};

    /// A paddle, and the ball it last hit.
    #[derive(Debug, Clone, Serialize, Deserialize, Shape)]
    pub struct Paddle {
        /// How hard it hits.
        pub strength: f64,
        /// The ball it last hit.
        pub last: Option<super::pong::Ball>,
    }

    /// The paddle once it has hit `ball`: twice as strong as the ball was fast.
    ///
    /// ```luau
    /// local paddle = ping.hit({ speed = 2 })
    /// assert(paddle.strength == 4 and paddle.last ~= nil and paddle.last.speed == 2)
    /// ```
    pub fn hit(ball: super::pong::Ball) -> Paddle {
        Paddle { strength: ball.speed * 2.0, last: Some(ball) }
    }
}

#[mlua_ir::module("@demo/pong")]
pub mod pong {
    use mlua_ir::Shape;
    use serde::{Deserialize, Serialize};

    /// A ball in play.
    #[derive(Debug, Clone, Serialize, Deserialize, Shape)]
    pub struct Ball {
        /// How fast it goes.
        pub speed: f64,
    }

    /// The ball once `paddle` has hit it: as fast as the paddle is strong.
    pub fn bounce(paddle: super::ping::Paddle) -> Ball {
        Ball { speed: paddle.strength }
    }

    /// The spin `paddle` puts on a ball: a turn a second for each unit of strength. Its type is one of
    /// `@shared/types`, whose file pong's requires as `shared_types`: the shared file of ping's and pong's types is
    /// required under another name.
    pub fn spin(paddle: super::ping::Paddle) -> super::shared_types::Spin {
        super::shared_types::Spin { turns: paddle.strength }
    }
}

#[mlua_ir::module("@shared/types")]
pub mod shared_types {
    use mlua_ir::Shape;
    use serde::{Deserialize, Serialize};

    /// How a ball spins.
    #[derive(Debug, Clone, Serialize, Deserialize, Shape)]
    pub struct Spin {
        /// Turns a second.
        pub turns: f64,
    }

    /// No spin at all.
    pub fn none() -> Spin {
        Spin { turns: 0.0 }
    }
}

#[mlua_ir::module("@demo/shared_types_")]
pub mod spun {
    /// The spin a ball gets at `speed` from a paddle of `grip`: a turn a second for each unit of both.
    pub fn spun(speed: f64, grip: super::grip::Grip) -> super::shared_types::Spin {
        super::shared_types::Spin { turns: speed * grip.factor }
    }
}

#[mlua_ir::module("module")]
pub mod grip {
    use mlua_ir::Shape;
    use serde::{Deserialize, Serialize};

    /// How well a paddle holds a ball.
    #[derive(Debug, Clone, Serialize, Deserialize, Shape)]
    pub struct Grip {
        /// What the speed is multiplied by.
        pub factor: f64,
    }

    /// The grip of a paddle that holds a ball as it comes.
    pub fn plain() -> Grip {
        Grip { factor: 1.0 }
    }
}

#[mlua_ir::module("@demo/shout.v2")]
pub mod shout {
    /// `error`, shouted. The module is `shout_v2` in its definitions file and its examples: its name's last part,
    /// as an identifier.
    ///
    /// ```luau
    /// assert(shout_v2.shout("careful") == "CAREFUL")
    /// ```
    pub fn shout(error: String) -> String {
        error.to_uppercase()
    }
}

#[mlua_ir::module(globals)]
pub mod edges {
    /// A ball served at `speed`.
    ///
    /// ```luau
    /// assert(serve(5).speed == 5)
    /// ```
    pub fn serve(speed: f64) -> super::pong::Ball {
        super::pong::Ball { speed }
    }
}
