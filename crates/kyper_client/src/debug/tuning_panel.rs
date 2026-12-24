//! The tuning panel (F2): one window on the right edge with a collapsible section per
//! config resource, the looks open and the gameplay closed. Each section can reset its
//! resource to the `Default` and copy its values (`{:#?}`, also logged), to paste the tuned
//! ones into the `Default` impl.

use std::fmt::Debug;

use bevy::{ecs::component::Mutable, prelude::*};
use bevy_egui::{EguiContext, EguiPrimaryContextPass, PrimaryEguiContext, egui};
use bevy_inspector_egui::bevy_inspector;
use kyper_sim::{asteroid::AsteroidFieldConfig, prelude::*};

use crate::camera::RetroLooks;
use crate::crystals::CrystalLooks;
use crate::dust_motes::DustMoteLooks;
use crate::glimpse::GlimpseLooks;
use crate::graphics::{GraphicsMode, RenderScale};
use crate::headline::HeadlineFont;
use crate::lighting::{FogStyle, HazeLooks, LampLooks, OcclusionLooks, SceneLooks, StarLooks};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        EguiPrimaryContextPass,
        show.run_if(bevy::input::common_conditions::input_toggle_active(
            std::env::var_os("KYPER_TUNING_PANEL").is_some(),
            KeyCode::F2,
        )),
    );
}

fn show(world: &mut World) {
    let Ok(egui_context) = world
        .query_filtered::<&mut EguiContext, With<PrimaryEguiContext>>()
        .single(world)
    else {
        return;
    };
    let mut egui_context = egui_context.clone();

    egui::Window::new("Tuning (F2)")
        .anchor(egui::Align2::RIGHT_TOP, [-8.0, 8.0])
        .default_width(360.0)
        .resizable(true)
        .vscroll(true)
        .show(egui_context.get_mut(), |ui| {
            ui.heading("Look");
            section::<GraphicsMode>(world, ui, true);
            section::<RenderScale>(world, ui, true);
            section::<HeadlineFont>(world, ui, true);
            section::<SceneLooks>(world, ui, true);
            section::<StarLooks>(world, ui, true);
            section::<HazeLooks>(world, ui, true);
            section::<LampLooks>(world, ui, true);
            section::<FogStyle>(world, ui, true);
            section::<DustMoteLooks>(world, ui, true);
            section::<CrystalLooks>(world, ui, true);
            section::<GlimpseLooks>(world, ui, false);
            section::<OcclusionLooks>(world, ui, true);
            section::<RetroLooks>(world, ui, true);

            ui.separator();
            ui.heading("Gameplay");
            ui.label("On a client of a server, this tunes only the local prediction.");
            ui.label("A client flies with the server's collision and turn assist switches.");
            section::<CollisionAssistConfig>(world, ui, true);
            section::<TurnAssistConfig>(world, ui, true);
            section::<ShipConfig>(world, ui, false);
            section::<ModuleConfig>(world, ui, false);
            section::<CannonConfig>(world, ui, false);
            section::<BeamConfig>(world, ui, false);
            section::<ImpactConfig>(world, ui, false);
            section::<AsteroidFieldConfig>(world, ui, false);
            section::<CrystalConfig>(world, ui, false);
            section::<CanisterConfig>(world, ui, false);
            section::<LightConfig>(world, ui, false);
            section::<MegastructureConfig>(world, ui, false);
            section::<ConcealmentConfig>(world, ui, false);
            section::<ItemConfig>(world, ui, false);
        });
}

/// A collapsible section editing the resource `T`, with buttons to reset and copy it.
fn section<T>(world: &mut World, ui: &mut egui::Ui, default_open: bool)
where
    T: Resource<Mutability = Mutable> + Reflect + TypePath + Default + Debug,
{
    egui::CollapsingHeader::new(T::short_type_path())
        .default_open(default_open)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Reset").clicked() {
                    *world.resource_mut::<T>() = T::default();
                }
                if ui
                    .button("Copy")
                    .on_hover_text("Copy the values (also logged)")
                    .clicked()
                {
                    let values = format!("{:#?}", world.resource::<T>());
                    info!("{values}");
                    ui.ctx().copy_text(values);
                }
            });
            bevy_inspector::ui_for_resource::<T>(world, ui);
        });
}
