//! Checks that a key grab on gamescope's Xwayland works while the game has focus.
//!
//!   cargo run -p uma_platform --example hotkey_probe [-- [--fake] [--display :N]]
//!
//! The display defaults to gamescope's Xwayland.
//! Grabs F8 and F9 and prints presses for 15 s (2 s with `--fake`). With `--fake`, it first presses F8 itself
//! through XTEST. That happens only once the grab is in place, and a grabbed key goes only
//! to the grabbing client, so the game never receives it.

#[cfg(target_os = "linux")]
fn main() -> Result<(), String> {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("hotkey_probe checks the X key grab under gamescope (Linux only)");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::time::{Duration, Instant};

    use uma_platform::FKey;
    use uma_platform::hotkeys::Hotkeys;
    use uma_platform::overlay::find_display;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt as _;
    use x11rb::protocol::xtest::ConnectionExt as _;

    pub fn main() -> Result<(), String> {
        let args: Vec<String> = std::env::args().collect();
        let display = match args.iter().position(|a| a == "--display") {
            Some(i) => args.get(i + 1).cloned().ok_or("--display needs a value")?,
            None => find_display()?,
        };
        let keys = [FKey::new(8).unwrap(), FKey::new(9).unwrap()];
        let mut hk = Hotkeys::open_on(&display, &keys)?;
        println!("grabbed F8, F9 on {display}");
        if args.iter().any(|a| a == "--fake") {
            let (conn, _) = x11rb::connect(Some(&display)).map_err(|e| e.to_string())?;
            let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
            let map = conn
                .get_keyboard_mapping(min, max - min + 1)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
            let per = map.keysyms_per_keycode as usize;
            let code = min
                + map
                    .keysyms
                    .chunks(per)
                    .position(|s| s.contains(&0xFFC5))
                    .ok_or("no F8")? as u8;
            let root = conn.setup().roots[0].root;
            for kind in [2u8, 3u8] {
                // KeyPress = 2, KeyRelease = 3.
                conn.xtest_fake_input(kind, code, 0, root, 0, 0, 0)
                    .map_err(|e| e.to_string())?;
            }
            conn.flush().map_err(|e| e.to_string())?;
            println!("faked F8 (keycode {code})");
        }
        let secs = if args.iter().any(|a| a == "--fake") {
            2
        } else {
            15
        };
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            for k in hk.poll()? {
                println!("pressed {k}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
}
