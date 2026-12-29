//! Scratch: what evenly spaced movies give, byte by byte.
use bae_media::{FrameRequest, MediaFormats, OpenOptions};
use std::hash::{Hash as _, Hasher as _};
use std::path::Path;

fn look(formats: &MediaFormats, label: &str) {
    let mut names = Vec::new();
    for folder in [
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
        std::env::var_os("BAE_EVEN").unwrap().into(),
    ] {
        names.extend(
            std::fs::read_dir(folder)
                .unwrap()
                .map(|e| e.unwrap().path()),
        );
    }
    names.retain(|p| {
        p.extension().is_some_and(|e| {
            ["mp4", "mov", "mkv", "ts", "webm", "avi", "mts"]
                .iter()
                .any(|x| e == *x)
        })
    });
    names.sort();
    for path in names {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut source = match formats.open(&path, &OpenOptions::default()) {
            Ok(source) => source,
            Err(e) => {
                println!("EVEN {label} {name}: {}", e.to_string().replace('\n', " "));
                continue;
            }
        };
        let info = source.info().clone();
        let Some(video) = info.video else { continue };
        let count = video.frame_count.unwrap() as i64;
        let mut ways = Vec::new();
        // What each frame was when it came in order, and how many are another after a jump.
        let mut first = std::collections::HashMap::new();
        let mut others = Vec::new();
        let on: Vec<i64> = (0..count).collect();
        let jumps: Vec<i64> = (0..60).map(|i| i * 7919 % count).collect();
        for asked in [on, jumps] {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            let mut errors = 0;
            for index in asked {
                match source.decode_cpu(&FrameRequest::new(index)) {
                    Ok(frame) => {
                        frame.data.hash(&mut hash);
                        let mut own = std::collections::hash_map::DefaultHasher::new();
                        frame.data.hash(&mut own);
                        let own = own.finish();
                        if *first.entry(index).or_insert(own) != own {
                            others.push(index);
                        }
                    }
                    Err(_) => errors += 1,
                }
            }
            ways.push(format!("{:x} errors {errors}", hash.finish()));
        }
        println!(
            "EVEN {label} {name}: {} {}x{} {count} at {:?}: {ways:?}, other after a jump: {others:?}",
            info.format, video.width, video.height, video.frame_rate
        );
    }
}

#[test]
fn install() {
    bae_media::component::install(&Default::default()).unwrap();
    assert!(bae_media::component::installed());
}

#[test]
fn even_as_the_app() {
    assert!(bae_media::component::installed());
    look(&MediaFormats::builtin(), "app");
}

#[test]
fn even_component() {
    assert!(bae_media::component::installed());
    let all = MediaFormats::builtin();
    look(
        &MediaFormats::from_formats(all.iter().filter(|format| format.id() == "ffmpeg").cloned()),
        "component",
    );
}
