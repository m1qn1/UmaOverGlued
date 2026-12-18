//! A window that passes for the game (title "Umamusume", class "UnityWndClass") and shows
//! still images, to try the Windows build without the game (on Windows or under Wine).
//!
//!   fake_game [FRAME.png | DIR]... [--interval-ms N]
//!
//! With no images it shows a test pattern. Right arrow / space: next image, left arrow:
//! previous. `--interval-ms` steps through the images by itself. Recorded veteran-list
//! frames (`local/dump_N/frames/live/`) make the overlay draw real boxes.

#[cfg(windows)]
fn main() -> Result<(), String> {
    use std::path::PathBuf;
    use std::time::Duration;

    use uma_platform::win::fake_game::{FakeGame, test_pattern};

    let mut paths: Vec<PathBuf> = Vec::new();
    let mut interval = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--interval-ms" {
            let v = args.next().ok_or("--interval-ms needs a value")?;
            interval = Some(Duration::from_millis(
                v.parse().map_err(|_| "bad --interval-ms")?,
            ));
            continue;
        }
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&p)
                .map_err(|e| format!("{}: {e}", p.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|f| f.extension().is_some_and(|x| x.eq_ignore_ascii_case("png")))
                .collect();
            files.sort();
            paths.extend(files);
        } else {
            paths.push(p);
        }
    }
    let images = if paths.is_empty() {
        vec![test_pattern(1280, 720)]
    } else {
        paths
            .iter()
            .map(|p| {
                image::open(p)
                    .map(|i| i.to_rgba8())
                    .map_err(|e| format!("{}: {e}", p.display()))
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let size = images[0].dimensions();
    let game = FakeGame::open(images, size)?;
    println!(
        "fake game: {} image(s), {}×{}; close the window to quit",
        game.len(),
        size.0,
        size.1
    );
    match interval {
        Some(step) => {
            while game.is_open() {
                std::thread::sleep(step);
                game.show(game.index() + 1);
            }
        }
        None => game.wait(),
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("fake_game is for the Windows build (run it on Windows or under Wine)");
}
