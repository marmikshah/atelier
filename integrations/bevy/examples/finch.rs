use atelier_bevy::{AtelierAtlas, AtelierPlugin};
use bevy::{asset::LoadState, prelude::*};

#[derive(Resource)]
struct Pending(Handle<AtelierAtlas>);

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(AssetPlugin {
            file_path: concat!(env!("CARGO_MANIFEST_DIR"), "/../fixtures").into(),
            ..default()
        }))
        .add_plugins(AtelierPlugin)
        .add_systems(Startup, setup)
        .add_systems(Update, show)
        .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    commands.spawn(Camera2d);
    commands.insert_resource(Pending(server.load("birds.json")));
}

fn show(
    mut commands: Commands,
    server: Res<AssetServer>,
    pending: Option<Res<Pending>>,
    atlases: Res<Assets<AtelierAtlas>>,
) {
    let Some(pending) = pending else { return };
    if let Some(atlas) = atlases.get(&pending.0) {
        match atlas.play("finch", Some("glide")) {
            Ok(clip) => {
                commands.spawn((clip, Transform::from_scale(Vec3::splat(24.0))));
            }
            Err(e) => eprintln!("{e}"),
        }
    } else if let LoadState::Failed(error) = server.load_state(pending.0.id()) {
        eprintln!("Failed to load the finch: {error}");
    } else {
        return;
    }
    commands.remove_resource::<Pending>();
}
