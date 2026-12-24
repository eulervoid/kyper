//! Holding a button launches from anywhere on the base station, or readies up once joined
//! ([`ui::LaunchPress`]): the Launch button fills while it is held, and is pressed once it is full.

use bevy::{input_focus::InputFocus, prelude::*, ui::InteractionDisabled, ui_widgets::Activate};

use super::{LaunchButton, PageSet, ShownPlayer, show_launch, shown_device};
use crate::button_labels::{ButtonCaps, PadButton};
use crate::controls_screen;
use crate::prompt::{PromptText, prompt};
use crate::roster::Roster;
use crate::ui::{self, GAP, TEXT_SIZE, UiFont, colors};

/// How long the button is held to launch.
const HOLD_SECS: f32 = 0.8;

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<LaunchHold>().add_systems(
        Update,
        (
            hold_to_launch.run_if(not(controls_screen::is_open)),
            show_launch_hold,
        )
            .chain()
            // Which says whether there is anything to launch.
            .after(show_launch)
            .in_set(PageSet::Show),
    );
}

#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
enum LaunchHold {
    #[default]
    Released,
    Filling {
        secs: f32,
    },
    /// It launched, or couldn't: the button has to be let go before it counts again.
    Spent,
}

impl LaunchHold {
    fn after(self, held: bool, enabled: bool, delta_secs: f32) -> Self {
        match self {
            _ if !held => LaunchHold::Released,
            _ if !enabled => LaunchHold::Spent,
            LaunchHold::Released => LaunchHold::Filling { secs: 0.0 },
            LaunchHold::Filling { secs } => LaunchHold::Filling {
                secs: secs + delta_secs,
            },
            LaunchHold::Spent => LaunchHold::Spent,
        }
    }

    /// How full the Launch button is, from 0 to 1.
    fn share(self) -> f32 {
        match self {
            LaunchHold::Filling { secs } => (secs / HOLD_SECS).min(1.0),
            LaunchHold::Released | LaunchHold::Spent => 0.0,
        }
    }
}

/// The part of the Launch button that is full.
#[derive(Component)]
struct LaunchFill;

/// Names the button to hold, on the Launch button.
#[derive(Component)]
struct LaunchHoldHint;

pub(super) fn spawn_launch_hold(button: &mut ChildSpawnerCommands, font: &UiFont) {
    button.spawn((
        LaunchFill,
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            bottom: px(0),
            width: percent(0),
            ..default()
        },
        BackgroundColor(Color::NONE),
        // Behind the caption.
        ZIndex(-1),
    ));
    button.spawn((
        LaunchHoldHint,
        PromptText::default(),
        font.text("", TEXT_SIZE, colors::SECONDARY_TEXT),
        ui::RestingColor(colors::SECONDARY_TEXT),
        TextLayout::no_wrap(),
        Node {
            position_type: PositionType::Absolute,
            right: px(GAP),
            // As far down as the caption (`ui::menu_button`).
            top: px(4),
            ..default()
        },
    ));
}

fn hold_to_launch(
    mut commands: Commands,
    time: Res<Time<Real>>,
    press: ui::LaunchPress,
    button: Single<(Entity, Has<InteractionDisabled>), With<LaunchButton>>,
    mut hold: ResMut<LaunchHold>,
) {
    let (button, disabled) = *button;
    let mut next = hold.after(press.is_held(), !disabled, time.delta_secs());
    if next.share() >= 1.0 {
        commands.trigger(Activate { entity: button });
        next = LaunchHold::Spent;
    }
    hold.set_if_neq(next);
}

fn show_launch_hold(
    hold: Res<LaunchHold>,
    focus: Res<InputFocus>,
    typing: ui::Typing,
    caps: ButtonCaps,
    roster: Res<Roster>,
    player: Res<ShownPlayer>,
    button: Single<Entity, With<LaunchButton>>,
    fill: Single<(&mut Node, &mut BackgroundColor), With<LaunchFill>>,
    mut hint: Single<&mut PromptText, With<LaunchHoldHint>>,
) {
    let (mut node, mut color) = fill.into_inner();
    let width = percent(hold.share() * 100.0);
    if node.width != width {
        node.width = width;
    }
    let fill_color = match focus.get() == Some(*button) {
        true => colors::HOLD_FILL_ON_HIGHLIGHT,
        false => colors::HOLD_FILL,
    };
    color.set_if_neq(BackgroundColor(fill_color));
    let device = shown_device(&roster, player.0);
    let shown = match typing.on(device) {
        true => PromptText::default(),
        false => prompt![
            "HOLD ",
            caps.fixed(device, ui::LAUNCH_KEY, PadButton::Launch)
        ],
    };
    hint.set_if_neq(shown);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::input::{
        ButtonState, InputPlugin,
        gamepad::{
            GamepadConnection, GamepadConnectionEvent, RawGamepadButtonChangedEvent,
            RawGamepadEvent,
        },
        keyboard::{Key, KeyboardInput, NativeKey},
    };
    use bevy::input_focus::{FocusCause, InputFocusPlugin};
    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;
    use bevy::ui_widgets::TextInput;
    use bevy_enhanced_input::prelude::EnhancedInputPlugin;

    use super::*;
    use crate::GameState;
    use crate::button_labels::{ButtonLayout, LayoutChoice};
    use crate::roster::InputDevice;

    const LAYOUTS: [ButtonLayout; 3] = [
        ButtonLayout::Xbox,
        ButtonLayout::Nintendo,
        ButtonLayout::PlayStation,
    ];
    /// What passes with each update.
    const STEP_SECS: f32 = 0.1;

    #[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
    struct Done {
        launches: usize,
        switches: usize,
        quick_moves: usize,
    }

    const NOTHING: Done = Done {
        launches: 0,
        switches: 0,
        quick_moves: 0,
    };

    /// The base station's input and its Launch button, which has the focus.
    struct Bench {
        app: App,
        button: Entity,
    }

    impl Bench {
        fn new() -> Self {
            let mut app = App::new();
            app.add_plugins((
                MinimalPlugins,
                StatesPlugin,
                AssetPlugin::default(),
                bevy::scene::ScenePlugin,
                InputPlugin,
                InputFocusPlugin,
                EnhancedInputPlugin,
            ))
            .init_asset::<Font>()
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
                STEP_SECS,
            )))
            .insert_state(GameState::BaseStation)
            .init_resource::<Roster>()
            .init_resource::<LaunchHold>()
            .init_resource::<Done>()
            .add_plugins(ui::plugin)
            .add_systems(Update, hold_to_launch)
            .add_observer(|_: On<ui::SwitchPlayer>, mut done: ResMut<Done>| done.switches += 1)
            .add_observer(|_: On<ui::QuickMove>, mut done: ResMut<Done>| done.quick_moves += 1);
            let button = app
                .world_mut()
                .spawn((LaunchButton, ui::MenuItem))
                .observe(|_: On<Activate>, mut done: ResMut<Done>| done.launches += 1)
                .id();
            app.finish();
            app.update();
            let mut bench = Self { app, button };
            bench.focus(button);
            bench
        }

        fn focus(&mut self, entity: Entity) {
            let mut focus = self.app.world_mut().resource_mut::<InputFocus>();
            focus.set(entity, FocusCause::Navigated);
        }

        /// A gamepad that plays, alone or as the second player.
        fn gamepad(&mut self, layout: ButtonLayout, join: fn(&mut Roster, InputDevice)) -> Entity {
            let world = self.app.world_mut();
            let gamepad = world.spawn(LayoutChoice::Chosen(layout)).id();
            let connected = GamepadConnection::Connected {
                name: "test".into(),
                vendor_id: None,
                product_id: None,
            };
            world.write_message(GamepadConnectionEvent::new(gamepad, connected));
            self.app.update();
            let mut roster = self.app.world_mut().resource_mut::<Roster>();
            join(&mut roster, InputDevice::Gamepad(gamepad));
            self.wait(0.2);
            gamepad
        }

        fn set_button(&mut self, gamepad: Entity, button: GamepadButton, value: f32) {
            let change = RawGamepadButtonChangedEvent::new(gamepad, button, value);
            let world = self.app.world_mut();
            world.write_message(RawGamepadEvent::Button(change));
        }

        fn hold_button(&mut self, gamepad: Entity, button: GamepadButton, secs: f32) {
            self.set_button(gamepad, button, 1.0);
            self.wait(secs);
            self.set_button(gamepad, button, 0.0);
            self.wait(0.2);
        }

        fn set_key(&mut self, key_code: KeyCode, state: ButtonState) {
            self.app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        }

        fn wait(&mut self, secs: f32) {
            for _ in 0..(secs / STEP_SECS).round() as usize {
                self.app.update();
            }
        }

        fn share(&self) -> f32 {
            self.app.world().resource::<LaunchHold>().share()
        }

        /// What was done since the last time.
        fn done(&mut self) -> Done {
            std::mem::take(&mut *self.app.world_mut().resource_mut::<Done>())
        }
    }

    const LAUNCHED: Done = Done {
        launches: 1,
        ..NOTHING
    };

    #[test]
    fn a_full_hold_launches_once() {
        for layout in LAYOUTS {
            let mut bench = Bench::new();
            let gamepad = bench.gamepad(layout, Roster::take_over);
            let launch = layout.position(PadButton::Launch);
            bench.set_button(gamepad, launch, 1.0);
            bench.wait(0.5);
            assert!((0.3..0.7).contains(&bench.share()), "{}", bench.share());
            assert_eq!(bench.done(), NOTHING, "{layout:?}");
            bench.wait(0.6);
            assert_eq!(bench.done(), LAUNCHED, "{layout:?}");
            // Held on, it neither launches again nor sells or switches anything.
            bench.wait(2.0);
            assert_eq!(bench.share(), 0.0);
            bench.set_button(gamepad, launch, 0.0);
            bench.wait(0.2);
            assert_eq!(bench.done(), NOTHING, "{layout:?}");
            bench.hold_button(gamepad, launch, 1.1);
            assert_eq!(bench.done(), LAUNCHED, "{layout:?} again");

            let quick_move = layout.position(PadButton::QuickMove);
            bench.hold_button(gamepad, quick_move, 1.1);
            let moved = Done {
                quick_moves: 1,
                ..NOTHING
            };
            assert_eq!(bench.done(), moved, "{layout:?}");
        }
    }

    #[test]
    fn let_go_early_it_empties() {
        let mut bench = Bench::new();
        let gamepad = bench.gamepad(ButtonLayout::Xbox, Roster::take_over);
        for _ in 0..3 {
            bench.hold_button(gamepad, GamepadButton::North, 0.6);
            assert_eq!(bench.share(), 0.0);
        }
        assert_eq!(bench.done(), NOTHING);
    }

    /// Nor does it launch once it could, until it is pressed again.
    #[test]
    fn a_disabled_launch_does_not_fill() {
        let mut bench = Bench::new();
        let gamepad = bench.gamepad(ButtonLayout::Xbox, Roster::take_over);
        let button = bench.button;
        let world = bench.app.world_mut();
        world.entity_mut(button).insert(InteractionDisabled);
        bench.set_button(gamepad, GamepadButton::North, 1.0);
        bench.wait(0.5);
        assert_eq!(bench.share(), 0.0);
        let world = bench.app.world_mut();
        world.entity_mut(button).remove::<InteractionDisabled>();
        bench.wait(1.5);
        assert_eq!((bench.share(), bench.done()), (0.0, NOTHING));
        bench.set_button(gamepad, GamepadButton::North, 0.0);
        bench.wait(0.2);
        bench.hold_button(gamepad, GamepadButton::North, 1.1);
        assert_eq!(bench.done(), LAUNCHED);
    }

    #[test]
    fn a_short_press_switches_the_player_and_a_hold_does_not() {
        for layout in LAYOUTS {
            let mut bench = Bench::new();
            let gamepad = bench.gamepad(layout, Roster::add_second);
            let launch = layout.position(PadButton::Launch);
            bench.set_button(gamepad, launch, 1.0);
            bench.wait(0.2);
            assert_eq!(bench.done(), NOTHING, "{layout:?} not before it is let go");
            bench.set_button(gamepad, launch, 0.0);
            bench.wait(0.2);
            let switched = Done {
                switches: 1,
                ..NOTHING
            };
            assert_eq!(bench.done(), switched, "{layout:?}");
            bench.hold_button(gamepad, launch, 0.6);
            assert_eq!(bench.done(), NOTHING, "{layout:?} thought better of it");
            bench.hold_button(gamepad, launch, 1.1);
            assert_eq!(bench.done(), LAUNCHED, "{layout:?}");
        }
    }

    #[test]
    fn the_key_launches_except_while_typing() {
        let mut bench = Bench::new();
        let field = bench.app.world_mut().spawn(TextInput).id();
        for (focused, done) in [(field, NOTHING), (bench.button, LAUNCHED)] {
            bench.focus(focused);
            bench.set_key(ui::LAUNCH_KEY, ButtonState::Pressed);
            bench.wait(1.1);
            assert_eq!(bench.done(), done);
            bench.set_key(ui::LAUNCH_KEY, ButtonState::Released);
            bench.wait(0.2);
        }
    }
}
