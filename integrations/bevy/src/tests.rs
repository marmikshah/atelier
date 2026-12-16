use super::*;
use bevy::asset::LoadState;
use std::{fs, time::Instant};

const FIXTURE: &[u8] = include_bytes!("../../fixtures/birds.json");

fn fixture() -> AtelierAtlas {
    AtelierAtlas {
        index: Index::parse(FIXTURE).unwrap(),
        pages: vec![Handle::default(), Handle::default()],
    }
}

#[test]
fn tags_loop_without_repeating_endpoints() {
    let atlas = fixture();
    for (tag, expected) in [
        ("blink", vec![0, 1, 2, 3, 0]),
        ("glide", vec![0, 1, 2, 1, 0]),
        ("rewind", vec![2, 1, 0, 2]),
        ("hover", vec![1, 1]),
    ] {
        let mut clip = atlas.play("finch", Some(tag)).unwrap();
        for i in expected {
            assert_eq!(clip.current().frame, i);
            let dt = clip.current().duration;
            clip.advance(dt);
        }
    }
    let mut clip = atlas.play("finch", Some("glide")).unwrap();
    assert_eq!(
        clip.advance(Duration::from_micros(420_000 * 1000 + 339_999))
            .frame,
        2
    );
    assert_eq!(clip.advance(Duration::from_micros(1)).frame, 1);
    assert!(atlas.play("finch", Some("unknown")).is_err());
    assert!(atlas.play("unknown", None).is_err());
    assert_eq!(atlas.play("star", None).unwrap().current().frame, 0);
}

#[test]
fn invalid_indexes_are_rejected_before_loading() {
    for (path, value) in [
        ("/version", serde_json::json!(2)),
        ("/pages/0/file", serde_json::json!("../bird.png")),
        ("/sprites/finch/frames/0/page", serde_json::json!(2)),
        ("/sprites/finch/frames/0/duration_ms", serde_json::json!(0)),
        (
            "/sprites/finch/frames/0/offset/0",
            serde_json::json!(u32::MAX),
        ),
        ("/sprites/finch/tags/0/to", serde_json::json!(99)),
    ] {
        let mut data: serde_json::Value = serde_json::from_slice(FIXTURE).unwrap();
        *data.pointer_mut(path).unwrap() = value;
        assert!(
            Index::parse(&serde_json::to_vec(&data).unwrap()).is_err(),
            "{path}"
        );
    }
}

fn app(root: &std::path::Path) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: root.to_string_lossy().into_owned(),
            ..default()
        },
    ))
    .init_asset::<Image>()
    .add_plugins(AtelierPlugin);
    app
}

fn load(app: &mut App) -> Result<Handle<AtelierAtlas>, String> {
    let server = app.world().resource::<AssetServer>().clone();
    let handle = server.load::<AtelierAtlas>("art/birds.json");
    let start = Instant::now();
    loop {
        app.update();
        match server.load_state(handle.id()) {
            LoadState::Failed(error) => return Err(error.to_string()),
            LoadState::Loaded => return Ok(handle),
            _ => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "asset load timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn real_asset_server_resolves_sibling_pages_and_preserves_trim_offsets() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("art");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("birds.json"), FIXTURE).unwrap();
    fs::write(
        dir.join("birds-0.png"),
        include_bytes!("../../fixtures/birds-0.png"),
    )
    .unwrap();
    let mut broken = app(temp.path());
    assert!(load(&mut broken).unwrap_err().contains("birds-1.png"));
    assert!(broken.world().resource::<Assets<AtelierAtlas>>().is_empty());
    fs::write(
        dir.join("birds-1.png"),
        include_bytes!("../../fixtures/birds-1.png"),
    )
    .unwrap();
    let mut game = app(temp.path());
    let handle = load(&mut game).unwrap();
    let atlas = game
        .world()
        .resource::<Assets<AtelierAtlas>>()
        .get(&handle)
        .unwrap();
    let mut clip = atlas.play("finch", None).unwrap();
    let first = clip.current().clone();
    assert_eq!(first.rect, Rect::new(2., 2., 10., 8.));
    assert!(first.anchor.0.abs_diff_eq(Vec2::new(0., 1. / 6.), 0.0001));
    assert_ne!(clip.advance(Duration::from_millis(100)).image, first.image);
    let third = clip.advance(Duration::from_millis(80));
    assert_eq!(first.image, third.image);
    assert_eq!(first.rect, third.rect);
    assert!(third.anchor.0.abs_diff_eq(Vec2::new(0., -1. / 6.), 0.0001));
    let blank = clip.advance(Duration::from_millis(160));
    assert_eq!(blank.rect.size(), Vec2::ONE);
    let texture = game
        .world()
        .resource::<Assets<Image>>()
        .get(&blank.image)
        .unwrap();
    assert_eq!(
        texture
            .get_color_at(blank.rect.min.x as u32, blank.rect.min.y as u32)
            .unwrap()
            .alpha(),
        0.
    );
    let entity = game.world_mut().spawn(clip).id();
    game.update();
    assert!(game.world().get::<Sprite>(entity).unwrap().rect.is_some());
}
