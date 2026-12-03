use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "atelier-replay-scale-{label}-{}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("tiny.recipe"),
        concat!(
            r#"{"name":"doc_new","arguments":{"doc_id":"48080aae-72aa-4f03-94ec-70b69e2791b0","name":"tiny","width":3,"height":2}}"#,
            "\n"
        ),
    )
    .unwrap();
    dir
}

fn replay(dir: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_atelier"))
        .current_dir(dir)
        .args(["replay", "tiny.recipe", "--home", "store"])
        .args(flags)
        .output()
        .unwrap()
}

#[test]
fn replay_exports_the_requested_gif_dimensions() {
    let dir = fixture("dimensions");
    for (flags, expected) in [
        (&["--export", "art.gif"][..], (12, 8)),
        (&["--export", "art.gif", "--scale", "1"], (3, 2)),
        (&["--scale", "2", "--export", "art.gif"], (6, 4)),
        (&["--export", "art.gif", "--scale", "16"], (48, 32)),
    ] {
        let output = replay(&dir, flags);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let gif = fs::read(dir.join("art.gif")).unwrap();
        assert!(gif.starts_with(b"GIF"));
        let width = u16::from_le_bytes([gif[6], gif[7]]);
        let height = u16::from_le_bytes([gif[8], gif[9]]);
        assert_eq!((width, height), expected, "{flags:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_replay_scales_fail_before_saving() {
    let dir = fixture("invalid");
    for flags in [
        &["--export", "art.gif", "--scale"][..],
        &["--export", "art.gif", "--scale", "0"],
        &["--export", "art.gif", "--scale", "17"],
        &["--export", "art.gif", "--scale", "-1"],
        &["--export", "art.gif", "--scale", "1.5"],
        &["--export", "art.gif", "--scale", "2", "--scale", "3"],
        &["--scale", "2"],
        &["--show", "--scale", "2"],
    ] {
        let output = replay(&dir, flags);
        assert_eq!(output.status.code(), Some(2), "{flags:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("--scale"),
            "{flags:?}"
        );
    }
    assert!(!dir.join("store").exists());
    assert!(!dir.join("art.gif").exists());
    fs::remove_dir_all(dir).unwrap();
}
