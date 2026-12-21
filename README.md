# UmaOverGlued

An overlay for *Umamusume: Pretty Derby* (Steam) that marks the veterans to transfer. Open the
veteran list (or the transfer screen) in the game, and UmaOverGlued paints a **red box** over
every veteran that passes none of your filters, and a **gray box** over your Team Trials team.
The filters work like [UmaGluer](https://github.com/m1qn1/UmaGluer)'s and move between the two as
a file.

**It never touches the game.** UmaOverGlued only reads the pixels of the game's window and draws
a click-through window on top. It doesn't read or change the game's memory, files or network
traffic, and it doesn't send input to the game.

## Download

Get the latest build from the [Releases](../../releases/latest) page:

- **Windows:** `UmaOverGlued.exe` (Windows 10 1903 or newer). It isn't signed, so SmartScreen
  may warn the first time: *More info → Run anyway*.
- **Linux:** `UmaOverGlued-x86_64.AppImage`. Make it executable (`chmod +x`) and run it.

## Setup

1. Export your veterans with umadump: `trained_chara_data.json` (Werseter's fork) or
   `data.json` (rockisch's fork).
2. Start UmaOverGlued and click **Import umadump…**, or drop the file on its window. The file is
   watched, so after the next umadump run the boxes follow.
3. Make your filters in the **Filters** tab: each one sets minimum spark stars (added up over
   the veteran and its parents, or on the veteran alone) and/or a minimum affinity; a veteran
   that passes any active filter is kept, the rest get red boxes. Pick your affinity target
   trainees there too if a filter uses them. Already have filters in UmaGluer? Use **Export**
   there and **Import…** here (or drop the file on the window); **Export…** here goes the other
   way. Importing adds to the filters you have, and replaces one with the same id.
4. Optionally, tick your Team Trials veterans in the **Team Trials** tab.
5. In the game, open the veteran list sorted by **Date Acquired** (either direction), with the
   list's own filters off.

Hotkeys (the game doesn't receive them; both can be changed): **F8** shows or hides the boxes,
**F9** labels every cell with its dump index and score.

The overlay draws nothing when it isn't sure. When the game has veterans that the dump
doesn't (or the other way around), it says **re-dump** instead of guessing. It also asks for a
new dump after a week (adjustable).

### Windows

Run the game **windowed at 1280×720**, the resolution the overlay is tested at. In Steam,
right-click the game → **Properties** → **Launch Options**, and enter:

    -screen-fullscreen 0 -screen-width 1280 -screen-height 720

These are the Unity engine's standard options; the game is a Unity game. No overlay can draw
over exclusive fullscreen. The overlay shows only while the game is the active window.

### Linux (Steam + Proton)

The game must run under **gamescope**. Set its launch options to, for example:

    gamescope -W 1280 -H 720 -- %command%

UmaOverGlued reads gamescope's PipeWire stream and draws on gamescope's own Xwayland, so the
overlay follows the game's window with no setup. You need PipeWire, as on any current desktop.

## Supported screens

- The **veteran list** and the **transfer screen**, sorted by Date Acquired (↓ or ↑), with the
  list's filters off. Other sorts, filters, and dialogs show a hint and no boxes.
- 1280×720 is the tested game resolution (see the launch options above). Other 16:9 sizes
  are scaled and should work.

## Settings and logs

| | Linux | Windows |
|---|---|---|
| Settings | `~/.config/umaoverglued/settings.json` | `%APPDATA%\UmaOverGlued\config\settings.json` |
| Log, saved frames | `~/.local/share/umaoverglued/` | `%APPDATA%\UmaOverGlued\data\` |

If the boxes are wrong, click **Save the frame on screen** and attach the PNG and
`uma_over_glued.log` to an issue. Don't attach your umadump file: it contains your account id.

## Building

    cargo build --release -p uma_over_glued

On Linux this needs PipeWire's headers and clang (`sudo dnf install pipewire-devel clang` or
`sudo apt install libpipewire-0.3-dev libclang-dev`).

The umadump parser, UmaGluer's filters, affinity and the game data come from
[uma-core](https://github.com/m1qn1/uma-core) (crate `uma_core`), which UmaGluer uses too, so
a filter rule changes in one place. To build against a local checkout next to this repo, put
this in `.cargo/config.toml` (git-ignored):

```toml
[patch."https://github.com/m1qn1/uma-core"]
uma_core = { path = "../uma-core/crates/uma_core" }
```

While the patch is active, Cargo records the local path in `Cargo.lock`: remove the patch and
run `cargo update -p uma_core` before committing `Cargo.lock`, or CI (`--locked`) fails.

The workspace:

| crate | what |
|---|---|
| `crates/vision` | reads a frame: screen, scroll position, scores, alignment with the dump |
| `crates/platform` | capture, overlay window and hotkeys (gamescope on Linux, Win32 on Windows) |
| `crates/app` | the app: control window (egui) and the overlay loop |
| `tools/analyze` | CLI: screenshot + dump + filters → annotated screenshot |

Development helpers:

- `packaging/windows-cross.sh`: builds the Windows executables on Linux in a container
  (MinGW).
- `packaging/wine-run.sh EXE`: runs a Windows executable under Wine on a virtual screen, in a
  container. `uma_over_glued.exe --fake-game FRAME.png|DIR` also opens a window that passes
  for the game and shows recorded frames, so the whole Windows app can be tried without the
  game (in the app's own process: Wine's `PrintWindow` can't reach another process). The
  `fake_game` and `capture_probe` examples (`crates/platform/examples`) do the same
  separately, and save one captured frame.
- `packaging/appimage.sh`: builds the AppImage.
- `cargo test -p uma_platform --test windows_live -- --ignored --test-threads=1` (on Windows):
  live checks of capture, overlay pixels, click-through and hotkeys against the fake game.

Releases: run *Actions → Deploy* (from `main`). It merges `main` into the `release` branch and
starts the Release workflow there, which builds both binaries and publishes them as the latest
release; a push to `release` made by hand does the same. `site/` is the download page (GitHub Pages).

## License

The code is under the [MIT License](LICENSE). Each release also has
`THIRD-PARTY-NOTICES.html`, the licenses of the open-source crates built into the binaries
(generated with `cargo-about` from `packaging/notices/`).

The game's data and images aren't covered by that license and belong to Cygames:
The game data built in from uma-core comes from [GameTora](https://gametora.com), and
`data/vision/` holds small crops of the game's interface used for screen detection.

Not affiliated with Cygames.
