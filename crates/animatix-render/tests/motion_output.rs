#![cfg(all(unix, feature = "video"))]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use animatix_render::encode::{render_gif_timeline, render_video_timeline};
use common::solid_rect_timeline;

#[allow(dead_code)] // Shared fixture module also provides unrelated scene builders.
mod common;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn gif_uses_the_normal_file_mode_after_umask() {
    let output = tempfile::tempdir().unwrap();
    let gif = output.path().join("new output.gif");
    let ordinary = output.path().join("ordinary");
    fs::write(&ordinary, b"reference").unwrap();
    render_gif_timeline(solid_rect_timeline(), 128, 128, 10, 0.2, &gif).unwrap();
    assert_eq!(image::open(&gif).unwrap().width(), 128);
    assert_eq!(mode(&gif), mode(&ordinary));
    assert_eq!(fs::read_dir(output.path()).unwrap().count(), 2);
}

#[test]
fn video_overwrites_symlink_target_without_changing_its_mode_or_the_link() {
    let output = tempfile::tempdir().unwrap();
    // Use the requested suffix to choose the muxer, even if the referent has no extension.
    let target = output.path().join("内容");
    let link = output.path().join("final edit.mp4");
    fs::write(&target, b"old content").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("内容", &link).unwrap();
    render_video_timeline(solid_rect_timeline(), 128, 128, 10, 0.2, &link).unwrap();
    assert_eq!(fs::read_link(&link).unwrap(), Path::new("内容"));
    assert_eq!(&fs::read(&target).unwrap()[4..8], b"ftyp");
    assert_eq!(mode(&target), 0o640);
    assert_eq!(fs::read_dir(output.path()).unwrap().count(), 2);
}
