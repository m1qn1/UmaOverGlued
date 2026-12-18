//! The control window: import the umadump and UmaGluer's filters, pick the Team Trials
//! team, set the hotkeys, and see what the overlay sees.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui::{self, Color32, RichText};
use uma_core::GameData;
use uma_core::inputs::load_dump;
use uma_platform::FKey;
use uma_vision::scene::Mark;

use crate::engine::{self, Command, Status};
use crate::inputs::{Inputs, human};
use crate::log::Log;
use crate::settings::{Dirs, FileKind, Settings, classify};

const RED: Color32 = Color32::from_rgb(230, 60, 60);
const YELLOW: Color32 = Color32::from_rgb(230, 180, 40);
const GREEN: Color32 = Color32::from_rgb(80, 190, 90);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Setup,
    TeamTrials,
    Log,
}

pub struct Gui {
    settings: Settings,
    /// What's on disk, to save only when something changed.
    saved: Settings,
    dirs: Dirs,
    engine: engine::Handle,
    log: Arc<Log>,
    tab: Tab,
    paste: String,
    tt_query: String,
    /// The result of the last import: (message, is an error).
    notice: Option<(String, bool)>,
    /// `--smoke`: frames drawn so far; the window closes after a few.
    smoke: Option<u32>,
}

impl Gui {
    pub fn new(settings: Settings, dirs: Dirs, engine: engine::Handle, log: Arc<Log>) -> Self {
        Self {
            saved: settings.clone(),
            settings,
            dirs,
            engine,
            log,
            tab: Tab::Setup,
            paste: String::new(),
            tt_query: String::new(),
            notice: None,
            smoke: None,
        }
    }

    /// Closes the window after a few frames (checks that the build starts and draws).
    pub fn smoke_test(&mut self) {
        self.smoke = Some(0);
    }

    /// Saves the settings and tells the engine what changed.
    fn commit(&mut self) {
        if self.settings == self.saved {
            return;
        }
        let (old, new) = (&self.saved, &self.settings);
        if Inputs::of(old) != Inputs::of(new) {
            self.engine.send(Command::Inputs(Inputs::of(new)));
        }
        if old.keys() != new.keys() {
            let (hide, debug) = new.keys();
            self.engine.send(Command::Keys { hide, debug });
        }
        if old.max_dump_age_days != new.max_dump_age_days {
            self.engine.send(Command::MaxDumpAge(new.max_dump_age_days));
        }
        if let Err(e) = self.settings.save(&self.dirs.settings) {
            self.log.line(format!("can't save the settings: {e}"));
        }
        self.saved = self.settings.clone();
    }

    fn notify(&mut self, msg: impl Into<String>, error: bool) {
        let msg = msg.into();
        self.log.line(&msg);
        self.notice = Some((msg, error));
    }

    /// Imports a file the user picked or dropped: a dump, filters, targets or a TT list.
    pub fn import_file(&mut self, path: &Path) {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => return self.notify(format!("{}: {e}", path.display()), true),
        };
        self.import_text(&text, Some(path));
    }

    fn import_text(&mut self, text: &str, path: Option<&Path>) {
        let name = path.map_or("the pasted text".to_string(), |p| p.display().to_string());
        match classify(text) {
            Ok(FileKind::Dump) => match path {
                Some(p) => match load_dump(p) {
                    Ok(d) => {
                        self.settings.dump = Some(absolute(p));
                        self.notify(
                            format!("imported the umadump: {} veterans", d.veterans.len()),
                            false,
                        );
                    }
                    Err(e) => self.notify(format!("not a umadump export: {e}"), true),
                },
                None => self.notify(
                    "that looks like a umadump: import it as a file (it's watched for changes)",
                    true,
                ),
            },
            Ok(FileKind::Filters(v)) => {
                self.settings.filters = v;
                let n = self.settings.parsed_filters().len();
                self.notify(format!("imported {n} filters from {name}"), false);
            }
            Ok(FileKind::Targets(ids)) => {
                let n = ids.len();
                self.settings.targets = ids;
                self.notify(format!("imported {n} affinity targets from {name}"), false);
            }
            Ok(FileKind::TeamTrials(ids)) => {
                let n = ids.len();
                self.settings.team_trials = ids;
                self.notify(
                    format!("imported a Team Trials team of {n} from {name}"),
                    false,
                );
            }
            Err(e) => self.notify(format!("{name}: {e}"), true),
        }
    }

    fn status_panel(&self, ui: &mut egui::Ui, s: &Status) {
        let dot = |ui: &mut egui::Ui, c: Color32, text: String| {
            ui.horizontal(|ui| {
                // Painted: the default fonts have no "●".
                let size = ui.text_style_height(&egui::TextStyle::Body);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), size * 0.3, c);
                ui.label(text);
            });
        };
        if s.dump.is_none() {
            dot(ui, YELLOW, "Import a umadump to start (Setup tab)".into());
            return;
        }
        dot(
            ui,
            if s.capturing { GREEN } else { Color32::GRAY },
            cap(&s.game),
        );
        if s.capturing && !s.overlay.is_empty() {
            dot(ui, Color32::GRAY, cap(&s.overlay));
        }
        if let Some(o) = &s.on_screen {
            let where_ = o
                .screen
                .clone()
                .unwrap_or_else(|| "Not the veteran list".into());
            let what = match o.problem {
                Some(p) => {
                    let c = if o.screen.is_some() {
                        YELLOW
                    } else {
                        Color32::GRAY
                    };
                    dot(ui, c, format!("{where_}: {}", p.message()));
                    None
                }
                None => Some(format!(
                    "{where_}: veterans #{}–#{}, {}/{} matched, {} red, {} gray",
                    o.range.map_or(0, |r| r.0 + 1),
                    o.range.map_or(0, |r| r.1 + 1),
                    o.good,
                    o.read,
                    o.red,
                    o.gray
                )),
            };
            if let Some(w) = what {
                dot(ui, GREEN, w);
            }
        }
        if let Some(h) = &s.health {
            if h.stale {
                let msg = match h.game_count.filter(|&g| g != h.dump_len) {
                    Some(g) => format!(
                        "Re-dump: the game has {g} veterans, the dump {}",
                        h.dump_len
                    ),
                    None => "Re-dump: the dump doesn't match the game any more".into(),
                };
                dot(ui, YELLOW, msg);
            } else if let Some(d) = h.old_days {
                dot(
                    ui,
                    YELLOW,
                    format!("Re-dump soon: the dump is {d} days old"),
                );
            }
        }
        if s.hidden {
            let key = FKey::parse(&self.settings.hide_key)
                .filter(|_| self.settings.hotkeys)
                .map_or(String::new(), |k| format!(" ({k} shows them)"));
            dot(ui, YELLOW, format!("Boxes hidden{key}"));
        }
    }

    fn setup_tab(&mut self, ui: &mut egui::Ui, s: &Status) {
        if let Some((msg, err)) = &self.notice {
            ui.label(RichText::new(msg).color(if *err { RED } else { GREEN }));
            ui.add_space(4.0);
        }

        ui.heading("Veterans (umadump)");
        match &self.settings.dump {
            Some(p) => {
                ui.label(RichText::new(p.display().to_string()).monospace());
            }
            None => {
                ui.label("No umadump imported yet.");
            }
        }
        if let Some(d) = &s.dump {
            let age = d
                .written
                .and_then(|w| SystemTime::now().duration_since(w).ok())
                .map_or(String::new(), |a| format!(", taken {} ago", human(a)));
            ui.label(format!(
                "{} veterans{age}: {} to transfer (red), {} on the Team Trials team (gray)",
                d.rows.len(),
                d.transfer,
                d.team_trials
            ));
            if !d.skipped.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "{} records couldn't be read (see the log)",
                        d.skipped.len()
                    ))
                    .color(YELLOW),
                );
            }
        }
        if let Some(e) = &s.dump_error
            && self.settings.dump.is_some()
        {
            ui.label(RichText::new(e).color(RED));
        }
        ui.horizontal(|ui| {
            if ui.button("Import umadump…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .set_title("umadump export (trained_chara_data.json or data.json)")
                    .add_filter("JSON", &["json"])
                    .pick_file()
            {
                self.import_file(&p);
            }
            ui.label(RichText::new("or drop the file on this window").weak());
        });
        ui.label(
            RichText::new(
                "The file is watched: run umadump again and the boxes follow. The game's list \
                 must be sorted by Date Acquired.",
            )
            .weak(),
        );

        ui.separator();
        ui.heading("Filters (UmaGluer)");
        let filters = self.settings.parsed_filters();
        if filters.is_empty() {
            ui.label("No filters: every veteran gets a red box.");
        }
        for f in &filters {
            let mut active = f.active;
            let label = format!(
                "{} ({} condition{})",
                f.name,
                f.conditions.len(),
                if f.conditions.len() == 1 { "" } else { "s" }
            );
            if ui.checkbox(&mut active, label).changed() {
                self.settings.set_filter_active(&f.id, active);
            }
        }
        if !filters.is_empty() && !filters.iter().any(|f| f.active) {
            ui.label(
                RichText::new("No active filter: every veteran gets a red box.").color(YELLOW),
            );
        }
        let names = target_names(&self.settings.targets);
        ui.label(if names.is_empty() {
            "Affinity targets: none".to_string()
        } else {
            format!("Affinity targets: {}", names.join(", "))
        });
        ui.horizontal(|ui| {
            if ui.button("Import file…").clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .set_title("UmaGluer filters or targets (JSON)")
                    .add_filter("JSON", &["json"])
                    .pick_file()
            {
                self.import_file(&p);
            }
            if !self.settings.targets.is_empty() && ui.button("Clear targets").clicked() {
                self.settings.targets.clear();
            }
        });
        egui::CollapsingHeader::new("Paste from UmaGluer").show(ui, |ui| {
            ui.label(
                "In UmaGluer, open the browser console (F12) and run \
                 copy(localStorage['umagluer.filters']) — or 'umagluer.targets' for the \
                 affinity targets — then paste here:",
            );
            ui.add(
                egui::TextEdit::multiline(&mut self.paste)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .code_editor(),
            );
            if ui.button("Import pasted JSON").clicked() {
                let text = std::mem::take(&mut self.paste);
                self.import_text(&text, None);
            }
        });

        ui.separator();
        ui.heading("Overlay");
        let mut shown = !s.hidden;
        if ui.checkbox(&mut shown, "Show boxes").changed() {
            self.engine.send(Command::Hidden(!shown));
        }
        let mut debug = s.debug;
        if ui
            .checkbox(
                &mut debug,
                "Debug labels (dump index and score on every cell)",
            )
            .changed()
        {
            self.engine.send(Command::Debug(debug));
            self.settings.debug_labels = debug;
        }
        ui.checkbox(
            &mut self.settings.hotkeys,
            "Hotkeys (the game doesn't get these keys)",
        );
        ui.add_enabled_ui(self.settings.hotkeys, |ui| {
            ui.horizontal(|ui| {
                key_picker(ui, "hide_key", &mut self.settings.hide_key);
                ui.label("show / hide the boxes");
            });
            ui.horizontal(|ui| {
                key_picker(ui, "debug_key", &mut self.settings.debug_key);
                ui.label("debug labels on / off");
            });
            if self.settings.hide_key == self.settings.debug_key {
                ui.label(RichText::new("The two keys must differ.").color(RED));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Ask for a new dump after");
            ui.add(
                egui::DragValue::new(&mut self.settings.max_dump_age_days)
                    .range(0..=365)
                    .suffix(" days"),
            );
            ui.label(RichText::new("(0 = never)").weak());
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(s.capturing, egui::Button::new("Save the frame on screen"))
                .on_hover_text("Saves what the game shows as a PNG, to attach to a bug report")
                .clicked()
            {
                self.engine.send(Command::SaveFrame);
                self.tab = Tab::Log;
            }
        });
        ui.label(
            RichText::new(
                "UmaOverGlued only reads the game's pixels and draws on top; it never touches \
                 the game's memory or input.",
            )
            .weak(),
        );
    }

    fn team_trials_tab(&mut self, ui: &mut egui::Ui, s: &Status) {
        let Some(d) = s.dump.clone() else {
            ui.label("Import a umadump first.");
            return;
        };
        ui.label(
            "Veterans on your Team Trials team get a gray box instead of a red one, whatever \
             the filters say. Newest first, like the game's list.",
        );
        ui.horizontal(|ui| {
            ui.label("Search:");
            ui.text_edit_singleline(&mut self.tt_query);
            if !self.settings.team_trials.is_empty() && ui.button("Clear team").clicked() {
                self.settings.team_trials.clear();
            }
        });
        ui.label(format!("{} on the team", self.settings.team_trials.len()));
        let q = self.tt_query.to_lowercase();
        let rows: Vec<(usize, &crate::inputs::VetRow)> = d
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                q.is_empty()
                    || r.name.to_lowercase().contains(&q)
                    || r.title.to_lowercase().contains(&q)
                    || r.score.is_some_and(|s| s.to_string().contains(&q))
            })
            .collect();
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            row_h,
            rows.len(),
            |ui, range| {
                for &(i, r) in &rows[range] {
                    let Some(id) = r.trained_chara_id else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        let mut on = self.settings.team_trials.contains(&id);
                        if ui.checkbox(&mut on, "").changed() {
                            if on {
                                self.settings.team_trials.push(id);
                            } else {
                                self.settings.team_trials.retain(|&x| x != id);
                            }
                        }
                        ui.label(RichText::new(format!("#{:<4}", i + 1)).monospace());
                        ui.label(
                            RichText::new(format!("{:>7}", r.score.map_or("?".into(), group)))
                                .monospace(),
                        );
                        let color = match r.mark {
                            Some(Mark::Transfer) => RED,
                            Some(Mark::TeamTrials) => Color32::GRAY,
                            None => ui.visuals().text_color(),
                        };
                        ui.label(RichText::new(&r.name).color(color));
                        ui.label(RichText::new(&r.title).weak());
                        ui.label(RichText::new(&r.acquired).weak());
                    });
                }
            },
        );
    }

    fn log_tab(&self, ui: &mut egui::Ui) {
        if let Some(p) = &self.log.path {
            ui.label(RichText::new(format!("Also written to {}", p.display())).weak());
        }
        egui::ScrollArea::both()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for l in self.log.lines() {
                    ui.label(RichText::new(l).monospace());
                }
            });
    }
}

impl eframe::App for Gui {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dropped: Vec<PathBuf> = ui.ctx().input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for p in dropped {
            self.import_file(&p);
        }
        let status = self.engine.status();
        egui::Panel::top("status").show(ui, |ui| {
            ui.add_space(4.0);
            self.status_panel(ui, &status);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Setup, "Setup");
                ui.selectable_value(&mut self.tab, Tab::TeamTrials, "Team Trials");
                ui.selectable_value(&mut self.tab, Tab::Log, "Log");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(crate::version()).weak());
                });
            });
            ui.add_space(2.0);
        });
        egui::CentralPanel::default_margins().show(ui, |ui| match self.tab {
            Tab::Setup => {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| self.setup_tab(ui, &status));
            }
            Tab::TeamTrials => self.team_trials_tab(ui, &status),
            Tab::Log => self.log_tab(ui),
        });
        self.commit();
        if let Some(n) = &mut self.smoke {
            *n += 1;
            ui.ctx().request_repaint();
            if *n == 5 {
                self.log.line("smoke test: drew 5 frames, closing");
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.commit();
        self.engine.stop();
    }
}

fn key_picker(ui: &mut egui::Ui, id: &str, key: &mut String) {
    egui::ComboBox::from_id_salt(id)
        .width(60.0)
        .selected_text(key.clone())
        .show_ui(ui, |ui| {
            for k in FKey::ALL {
                ui.selectable_value(key, k.to_string(), k.to_string());
            }
        });
}

/// Character names of affinity targets.
fn target_names(ids: &[i64]) -> Vec<String> {
    let data = GameData::bundled();
    ids.iter()
        .map(|&id| {
            data.trainees
                .values()
                .find(|t| t.character_id == id)
                .map_or_else(|| id.to_string(), |t| t.name.clone())
        })
        .collect()
}

/// 21868 → "21,868", as the game shows scores.
fn group(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_digits() {
        assert_eq!(group(21868), "21,868");
        assert_eq!(group(1983), "1,983");
        assert_eq!(group(999), "999");
        assert_eq!(group(1234567), "1,234,567");
    }
}
