//! The control window: import the umadump, make (or import) the filters and affinity
//! targets, pick the Team Trials team, set the hotkeys, and see what the overlay sees.
//! Styled like UmaGluer (see `theme`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Rect, RichText, Sense, Stroke, vec2,
};
use uma_core::Catalog;
use uma_core::inputs::load_dump;
use uma_platform::FKey;
use uma_vision::scene::Mark;

use crate::engine::{self, Command, Status};
use crate::filter_editor::{Builder, Search, search_combo};
use crate::inputs::{Inputs, human};
use crate::log::Log;
use crate::settings::{Dirs, FileKind, Settings, classify};
use crate::theme::{self, Btn};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Setup,
    Filters,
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
    /// The result of the last import or export: (message, is an error).
    notice: Option<(String, bool)>,
    /// The new-filter form.
    builder: Builder,
    target_pick: Option<usize>,
    target_search: Search,
    /// `--smoke`: frames drawn so far; the window closes after a few.
    smoke: Option<u32>,
    /// The last height asked of the window by `fit_window`.
    asked_height: f32,
}

/// The window's width (it isn't resizable): room for the filter conditions on one line.
pub const WIDTH: f32 = 600.0;

impl Gui {
    pub fn new(
        ctx: &egui::Context,
        settings: Settings,
        dirs: Dirs,
        engine: engine::Handle,
        log: Arc<Log>,
    ) -> Self {
        theme::install(ctx);
        Self {
            builder: Builder::new(!settings.targets.is_empty()),
            saved: settings.clone(),
            settings,
            dirs,
            engine,
            log,
            tab: Tab::Setup,
            paste: String::new(),
            tt_query: String::new(),
            notice: None,
            target_pick: None,
            target_search: Search::default(),
            smoke: None,
            asked_height: 0.0,
        }
    }

    /// Grows the window (the user can't resize it) until the Setup tab fits without scrolling;
    /// `overflow` is how much of the tab is cut off (0 on the other tabs: they hold lists of
    /// any length and scroll). It never grows past the screen (and shrinks to it: the starting
    /// size may not fit a small one), and never shrinks to the content, so it doesn't jump as
    /// status lines come and go.
    fn fit_window(&mut self, ctx: &egui::Context, overflow: f32) {
        // Not `viewport().inner_rect`: it's None on Wayland (no window positions there).
        let (inner, monitor) = ctx.input(|i| (i.viewport_rect(), i.viewport().monitor_size));
        let mut height = if overflow >= 0.5 {
            (inner.height() + overflow).ceil()
        } else {
            inner.height()
        };
        if let Some(m) = monitor.filter(|m| m.y > 300.0) {
            // Room for the title bar and a taskbar.
            height = height.min(m.y - 80.0);
        }
        // Once asked, wait for the window to take the size instead of asking again.
        if (height - inner.height()).abs() > 0.5 && (height - self.asked_height).abs() > 0.5 {
            self.asked_height = height;
            let size = vec2(WIDTH, height);
            // Wayland (winit) pins a non-resizable window with min = max = its size: move the
            // pins too, or the compositor keeps the old size.
            ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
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
                let (added, replaced) = self.settings.merge_filters(&v);
                let updated = if replaced > 0 {
                    format!(", {replaced} updated")
                } else {
                    String::new()
                };
                self.notify(
                    format!("imported filters from {name}: {added} new{updated}"),
                    false,
                );
                self.tab = Tab::Filters;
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

    fn pick_and_import(&mut self, title: &str) {
        if let Some(p) = rfd::FileDialog::new()
            .set_title(title)
            .add_filter("JSON", &["json"])
            .pick_file()
        {
            self.import_file(&p);
        }
    }

    fn export_filters(&mut self) {
        let Some(p) = rfd::FileDialog::new()
            .set_title("Export filters (for UmaGluer or another UmaOverGlued)")
            .set_file_name("umagluer-filters.json")
            .add_filter("JSON", &["json"])
            .save_file()
        else {
            return;
        };
        let n = self.settings.parsed_filters().len();
        match std::fs::write(&p, self.settings.export_filters()) {
            Ok(()) => self.notify(format!("exported {n} filters to {}", p.display()), false),
            Err(e) => self.notify(format!("can't write {}: {e}", p.display()), true),
        }
    }

    // ───────────── Header ─────────────

    fn header(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 98.0), Sense::hover());
        theme::paint_title_bar(ui, rect, CornerRadius::ZERO);
        // A gold rule under the bar, like the game's menu headers.
        ui.painter().rect_filled(
            Rect::from_min_max(rect.left_bottom() - vec2(0.0, 3.0), rect.right_bottom()),
            0.0,
            theme::GREEN_700,
        );
        let brand = theme::outlined_text(ui, rect.min + vec2(16.0, 8.0), "UmaOverGlued", 23.0);
        ui.painter().text(
            brand.left_bottom() + vec2(1.0, 0.0),
            Align2::LEFT_TOP,
            "OVERLAY CONTROLS",
            FontId::new(10.5, theme::bold()),
            Color32::from_white_alpha(225),
        );
        ui.painter().text(
            rect.right_top() + vec2(-16.0, 14.0),
            Align2::RIGHT_TOP,
            crate::version(),
            FontId::proportional(12.0),
            Color32::from_white_alpha(210),
        );
        let tabs = Rect::from_min_size(rect.min + vec2(12.0, 58.0), vec2(width - 24.0, 32.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(tabs), |ui| self.tabs(ui));
    }

    /// The view tabs: a segmented pill, like the game's list toggles.
    fn tabs(&mut self, ui: &mut egui::Ui) {
        let active = self
            .settings
            .parsed_filters()
            .iter()
            .filter(|f| f.active)
            .count();
        let items = [
            (Tab::Setup, "Setup", 0),
            (Tab::Filters, "Filters", active),
            (Tab::TeamTrials, "Team Trials", 0),
            (Tab::Log, "Log", 0),
        ];
        let font = FontId::new(14.0, theme::bold());
        let laid: Vec<_> = items
            .iter()
            .map(|&(tab, label, badge)| {
                // PLACEHOLDER: the color is picked when painted (selected or not).
                let g =
                    ui.painter()
                        .layout_no_wrap(label.into(), font.clone(), Color32::PLACEHOLDER);
                let badge = (badge > 0).then(|| {
                    ui.painter().layout_no_wrap(
                        badge.to_string(),
                        FontId::new(11.0, theme::bold()),
                        Color32::WHITE,
                    )
                });
                let w = g.size().x + 26.0 + badge.as_ref().map_or(0.0, |b| b.size().x + 14.0);
                (tab, g, badge, w)
            })
            .collect();
        let total: f32 = laid.iter().map(|l| l.3).sum::<f32>() + 4.0 * (laid.len() as f32 + 1.0);
        let (rect, _) = ui.allocate_exact_size(vec2(total, 32.0), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(
            rect,
            CornerRadius::same(99),
            Color32::from_rgba_unmultiplied(30, 80, 8, 70),
        );
        let mut x = rect.left() + 4.0;
        for (tab, galley, badge, w) in laid {
            let r = Rect::from_min_size(egui::pos2(x, rect.top() + 4.0), vec2(w, 24.0));
            x += w + 4.0;
            let resp = ui
                .interact(
                    r,
                    ui.scope_id().with(("tab", w as i32, x as i32)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                self.tab = tab;
            }
            let selected = self.tab == tab;
            let color = if selected {
                p.rect_filled(
                    r.translate(vec2(0.0, 2.0)),
                    CornerRadius::same(99),
                    Color32::from_rgba_unmultiplied(30, 80, 8, 90),
                );
                p.rect_filled(r, CornerRadius::same(99), Color32::WHITE);
                theme::GREEN_700
            } else if resp.hovered() {
                p.rect_filled(r, CornerRadius::same(99), Color32::from_white_alpha(36));
                Color32::WHITE
            } else {
                Color32::from_white_alpha(230)
            };
            let text_pos = egui::pos2(r.left() + 13.0, r.center().y - galley.size().y / 2.0);
            let text_w = galley.size().x;
            p.galley(text_pos, galley, color);
            if let Some(b) = badge {
                let br = Rect::from_min_size(
                    egui::pos2(text_pos.x + text_w + 6.0, r.center().y - 9.0),
                    vec2(b.size().x + 10.0, 18.0),
                );
                p.rect_filled(br, CornerRadius::same(99), theme::PINK);
                p.galley(br.center() - b.size() / 2.0, b, Color32::WHITE);
            }
        }
    }

    // ───────────── Status ─────────────

    fn status_panel(&self, ui: &mut egui::Ui, s: &Status) {
        if s.dump.is_none() {
            theme::dot(
                ui,
                theme::GOLD_DARK,
                "Import a umadump to start (Setup tab)",
            );
            return;
        }
        theme::dot(
            ui,
            if s.capturing {
                theme::GREEN_500
            } else {
                theme::MUTED
            },
            cap(&s.game),
        );
        if s.capturing && !s.overlay.is_empty() {
            theme::dot(ui, theme::MUTED, cap(&s.overlay));
        }
        if let Some(o) = &s.on_screen {
            let where_ = o
                .screen
                .clone()
                .unwrap_or_else(|| "Not the veteran list".into());
            match o.problem {
                Some(p) => {
                    let c = if o.screen.is_some() {
                        theme::GOLD_DARK
                    } else {
                        theme::MUTED
                    };
                    theme::dot(ui, c, format!("{where_}: {}", p.message()));
                }
                None => theme::dot(
                    ui,
                    theme::GREEN_500,
                    format!(
                        "{where_}: veterans #{}–#{}, {}/{} matched, {} red, {} gray",
                        o.range.map_or(0, |r| r.0 + 1),
                        o.range.map_or(0, |r| r.1 + 1),
                        o.good,
                        o.read,
                        o.red,
                        o.gray
                    ),
                ),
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
                theme::dot(ui, theme::GOLD_DARK, msg);
            } else if let Some(d) = h.old_days {
                theme::dot(
                    ui,
                    theme::GOLD_DARK,
                    format!("Re-dump soon: the dump is {d} days old"),
                );
            }
        }
        if s.hidden {
            let key = FKey::parse(&self.settings.hide_key)
                .filter(|_| self.settings.hotkeys)
                .map_or(String::new(), |k| format!(" ({k} shows them)"));
            theme::dot(ui, theme::GOLD_DARK, format!("Boxes hidden{key}"));
        }
    }

    fn notice_ui(&mut self, ui: &mut egui::Ui) {
        let Some((msg, err)) = &self.notice else {
            return;
        };
        let (fill, stroke, fg) = if *err {
            (
                theme::mix(theme::RED, Color32::WHITE, 0.88),
                theme::mix(theme::RED, Color32::WHITE, 0.5),
                theme::RED_DARK,
            )
        } else {
            (theme::GREEN_50, theme::GREEN_300, theme::GREEN_700)
        };
        let mut close = false;
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(2.0, stroke))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = theme::close_button(ui, "Dismiss").clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(theme::bold_text(msg.as_str(), 13.5).color(fg))
                                    .wrap(),
                            );
                        });
                    });
                });
            });
        ui.add_space(12.0);
        if close {
            self.notice = None;
        }
    }

    // ───────────── Setup ─────────────

    fn setup_tab(&mut self, ui: &mut egui::Ui, s: &Status) {
        theme::card(ui, |ui| {
            theme::section_title(ui, "Veterans (umadump)");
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
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(theme::bold_text(format!("{} veterans", d.rows.len()), 14.5));
                    ui.label(format!("{age}: "));
                    ui.label(
                        theme::bold_text(format!("{} to transfer", d.transfer), 14.5)
                            .color(theme::RED_DARK),
                    );
                    ui.label(RichText::new(" (red), ").color(theme::MUTED));
                    ui.label(
                        theme::bold_text(
                            format!("{} on the Team Trials team", d.team_trials),
                            14.5,
                        )
                        .color(theme::MUTED),
                    );
                    ui.label(RichText::new(" (gray)").color(theme::MUTED));
                });
                if !d.skipped.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "{} records couldn't be read (see the log)",
                            d.skipped.len()
                        ))
                        .color(theme::WARN_FG),
                    );
                }
            }
            if let Some(e) = &s.dump_error
                && self.settings.dump.is_some()
            {
                ui.label(RichText::new(e).color(theme::RED_DARK));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if theme::button(ui, Btn::Primary, "Import umadump…").clicked() {
                    self.pick_and_import("umadump export (trained_chara_data.json or data.json)");
                }
                theme::hint(ui, "or drop the file on this window");
            });
            theme::hint(
                ui,
                "The file is watched: run umadump again and the boxes follow. The game's list \
                 must be sorted by Date Acquired.",
            );
        });

        theme::card(ui, |ui| {
            theme::section_title(ui, "Filters");
            let filters = self.settings.parsed_filters();
            let active = filters.iter().filter(|f| f.active).count();
            if filters.is_empty() {
                ui.label("No filters: every veteran gets a red box.");
            } else {
                ui.label(format!(
                    "{} filter{}, {active} active. A veteran that passes an active filter is \
                     kept (no box).",
                    filters.len(),
                    plural(filters.len())
                ));
                if active == 0 {
                    ui.label(
                        RichText::new("No active filter: every veteran gets a red box.")
                            .color(theme::WARN_FG),
                    );
                }
            }
            ui.add_space(2.0);
            if theme::button(ui, Btn::Ghost, "Edit filters & targets").clicked() {
                self.tab = Tab::Filters;
            }
        });

        theme::card(ui, |ui| {
            theme::section_title(ui, "Overlay");
            let mut shown = !s.hidden;
            if toggle(ui, &mut shown, "Show boxes") {
                self.engine.send(Command::Hidden(!shown));
            }
            let mut debug = s.debug;
            if toggle(
                ui,
                &mut debug,
                "Debug labels (dump index and score on every cell)",
            ) {
                self.engine.send(Command::Debug(debug));
                self.settings.debug_labels = debug;
            }
            toggle(
                ui,
                &mut self.settings.hotkeys,
                "Hotkeys (the game doesn't get these keys)",
            );
            ui.add_enabled_ui(self.settings.hotkeys, |ui| {
                ui.indent("keys", |ui| {
                    ui.horizontal(|ui| {
                        key_picker(ui, "hide_key", &mut self.settings.hide_key);
                        ui.label("show / hide the boxes");
                    });
                    ui.horizontal(|ui| {
                        key_picker(ui, "debug_key", &mut self.settings.debug_key);
                        ui.label("debug labels on / off");
                    });
                    if self.settings.hide_key == self.settings.debug_key {
                        ui.label(RichText::new("The two keys must differ.").color(theme::RED_DARK));
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("Ask for a new dump after");
                ui.add(
                    egui::DragValue::new(&mut self.settings.max_dump_age_days)
                        .range(0..=365)
                        .suffix(" days"),
                );
                theme::hint(ui, "(0 = never)");
            });
            ui.add_space(4.0);
            if theme::button_enabled(ui, Btn::Ghost, "Save the frame on screen", s.capturing)
                .on_hover_text("Saves what the game shows as a PNG, to attach to a bug report")
                .clicked()
            {
                self.engine.send(Command::SaveFrame);
                self.tab = Tab::Log;
            }
        });
        theme::hint(
            ui,
            "UmaOverGlued only reads the game's pixels and draws on top; it never touches the \
             game's memory or input.",
        );
    }

    // ───────────── Filters ─────────────

    fn filters_tab(&mut self, ui: &mut egui::Ui) {
        let catalog = Catalog::bundled();
        let filters = self.settings.parsed_filters();

        theme::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::section_title(ui, "Your filters");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if theme::button_enabled(ui, Btn::Ghost, "Export…", !filters.is_empty())
                        .on_hover_text(
                            "Save them as a file UmaGluer (or another UmaOverGlued) imports",
                        )
                        .clicked()
                    {
                        self.export_filters();
                    }
                    if theme::button(ui, Btn::Ghost, "Import…")
                        .on_hover_text("Filters or targets exported from UmaGluer")
                        .clicked()
                    {
                        self.pick_and_import("Filters or affinity targets (JSON)");
                    }
                });
            });
            theme::hint(
                ui,
                "Each filter sets minimums a strong veteran meets. A veteran that passes any \
                 active filter is kept: it gets no box, leaving red boxes on the weaker ones to \
                 transfer. Switch a filter off to bring its veterans back without deleting it.",
            );
            ui.add_space(4.0);
            theme::note(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(theme::bold_text("Heads up: ", 13.0));
                    ui.label(
                        RichText::new(
                            "a veteran only needs to pass one active filter to be kept. All \
                             conditions inside a filter must be met, but filters don’t combine. \
                             To require several things at once, put them in the same filter.",
                        )
                        .size(13.0),
                    );
                });
            });
            ui.add_space(8.0);
            if filters.is_empty() {
                theme::hint(ui, "No filters yet. Make one below, or import them.");
            }
            let mut remove = None;
            for f in &filters {
                egui::Frame::new()
                    .fill(theme::SURFACE_2)
                    .stroke(Stroke::new(2.0, theme::BORDER))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin {
                        left: 12,
                        right: 8,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let mut on = f.active;
                            if theme::switch(ui, &mut on)
                                .on_hover_text(if on { "Active" } else { "Off" })
                                .changed()
                            {
                                self.settings.set_filter_active(&f.id, on);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if theme::close_button(ui, &format!("Delete filter {}", f.name))
                                        .clicked()
                                    {
                                        remove = Some(f.id.clone());
                                    }
                                    ui.with_layout(
                                        egui::Layout::top_down(egui::Align::Min),
                                        |ui| {
                                            let fade = |c: Color32| {
                                                if f.active { c } else { c.gamma_multiply(0.55) }
                                            };
                                            ui.label(
                                                theme::bold_text(f.name.as_str(), 14.5)
                                                    .color(fade(theme::FG)),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(catalog.describe_filter(f))
                                                        .size(12.5)
                                                        .color(fade(theme::MUTED)),
                                                )
                                                .wrap(),
                                            );
                                        },
                                    );
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }
            if let Some(id) = remove {
                self.settings.remove_filter(&id);
            }
        });

        theme::card(ui, |ui| {
            theme::section_title(ui, "New filter");
            self.builder.ui(ui, catalog);
            if let Some(e) = &self.builder.error {
                ui.label(theme::bold_text(e.as_str(), 13.5).color(theme::RED_DARK));
            }
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                if theme::button(ui, Btn::Primary, "Add filter").clicked() {
                    match self.builder.build(catalog, new_id()) {
                        Ok(f) => {
                            self.settings.add_filter(&f);
                            self.notify(format!("added the filter “{}”", f.name), false);
                            self.builder = Builder::new(!self.settings.targets.is_empty());
                        }
                        Err(e) => self.builder.error = Some(e),
                    }
                }
            });
        });

        theme::card(ui, |ui| {
            theme::section_title(ui, "Affinity targets");
            theme::hint(
                ui,
                "The umamusume you usually train. Filters with “Include target trainees” score \
                 each veteran by its best affinity as a parent for one of them.",
            );
            ui.add_space(4.0);
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                if self.settings.targets.is_empty() {
                    theme::hint(ui, "No targets yet.");
                }
                for &id in &self.settings.targets {
                    egui::Frame::new()
                        .fill(theme::GREEN_50)
                        .stroke(Stroke::new(2.0, theme::GREEN_300))
                        .corner_radius(CornerRadius::same(99))
                        .inner_margin(Margin {
                            left: 12,
                            right: 4,
                            top: 3,
                            bottom: 3,
                        })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let name = catalog.character_name(id);
                                ui.label(
                                    theme::bold_text(name.as_str(), 13.5).color(theme::GREEN_700),
                                );
                                if theme::close_button(ui, &format!("Remove {name}")).clicked() {
                                    remove = Some(id);
                                }
                            });
                        });
                }
            });
            if let Some(id) = remove {
                self.settings.targets.retain(|&t| t != id);
            }
            ui.add_space(4.0);
            let free: Vec<_> = catalog
                .characters
                .iter()
                .filter(|c| !self.settings.targets.contains(&c.id))
                .collect();
            let options: Vec<(String, String)> = free
                .iter()
                .map(|c| (c.name.clone(), String::new()))
                .collect();
            ui.horizontal(|ui| {
                if search_combo(
                    ui,
                    "add-target",
                    "Add a trainee…",
                    &options,
                    &mut self.target_pick,
                    &mut self.target_search,
                    240.0,
                ) && let Some(c) = self.target_pick.take().and_then(|i| free.get(i))
                {
                    self.settings.targets.push(c.id);
                }
                if !self.settings.targets.is_empty()
                    && theme::small_button(ui, Btn::Ghost, "Clear").clicked()
                {
                    self.settings.targets.clear();
                }
            });
        });

        theme::card(ui, |ui| {
            egui::CollapsingHeader::new(theme::bold_text("Paste JSON", 14.0))
                .id_salt("paste")
                .show(ui, |ui| {
                    theme::hint(
                        ui,
                        "For an UmaGluer without Export: open the browser console (F12) there \
                         and run copy(localStorage['umagluer.filters']) — or \
                         'umagluer.targets' for the affinity targets — then paste here:",
                    );
                    ui.add(
                        egui::TextEdit::multiline(&mut self.paste)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                    if theme::small_button(ui, Btn::Ghost, "Import pasted JSON").clicked() {
                        let text = std::mem::take(&mut self.paste);
                        self.import_text(&text, None);
                    }
                });
        });
    }

    // ───────────── Team Trials ─────────────

    fn team_trials_tab(&mut self, ui: &mut egui::Ui, s: &Status) {
        let Some(d) = s.dump.clone() else {
            theme::card(ui, |ui| {
                ui.label("Import a umadump first.");
            });
            return;
        };
        theme::card(ui, |ui| {
            theme::section_title(ui, "Team Trials team");
            theme::hint(
                ui,
                "Veterans on your Team Trials team get a gray box instead of a red one, \
                 whatever the filters say. Newest first, like the game's list.",
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.tt_query)
                        .hint_text("Search name, outfit or score")
                        .desired_width(240.0),
                );
                ui.label(
                    theme::bold_text(
                        format!("{} on the team", self.settings.team_trials.len()),
                        13.5,
                    )
                    .color(theme::GREEN_700),
                );
                if !self.settings.team_trials.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::small_button(ui, Btn::Ghost, "Clear team").clicked() {
                            self.settings.team_trials.clear();
                        }
                    });
                }
            });
        });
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
        egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(2.0, theme::BORDER))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                let row_h = ui.text_style_height(&egui::TextStyle::Body) + 10.0;
                egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                    ui,
                    row_h,
                    rows.len(),
                    |ui, range| {
                        for &(i, r) in &rows[range] {
                            let Some(id) = r.trained_chara_id else {
                                continue;
                            };
                            let mut on = self.settings.team_trials.contains(&id);
                            let fill = if on {
                                theme::GREEN_50
                            } else {
                                Color32::TRANSPARENT
                            };
                            egui::Frame::new()
                                .fill(fill)
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(4, 1))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut on, "").changed() {
                                            if on {
                                                self.settings.team_trials.push(id);
                                            } else {
                                                self.settings.team_trials.retain(|&x| x != id);
                                            }
                                        }
                                        ui.label(
                                            RichText::new(format!("#{:<4}", i + 1))
                                                .monospace()
                                                .color(theme::MUTED),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "{:>7}",
                                                r.score.map_or("?".into(), group)
                                            ))
                                            .monospace(),
                                        );
                                        let color = match r.mark {
                                            Some(Mark::Transfer) => theme::RED_DARK,
                                            Some(Mark::TeamTrials) => theme::MUTED,
                                            None => theme::FG,
                                        };
                                        ui.label(
                                            theme::bold_text(r.name.as_str(), 14.0).color(color),
                                        );
                                        ui.label(RichText::new(&r.title).color(theme::MUTED));
                                        ui.label(
                                            RichText::new(&r.acquired)
                                                .size(12.0)
                                                .color(theme::MUTED),
                                        );
                                    });
                                });
                        }
                    },
                );
            });
    }

    // ───────────── Log ─────────────

    fn log_tab(&self, ui: &mut egui::Ui) {
        if let Some(p) = &self.log.path {
            theme::hint(ui, format!("Also written to {}", p.display()));
            ui.add_space(4.0);
        }
        egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(Stroke::new(2.0, theme::BORDER))
            .corner_radius(CornerRadius::same(16))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for l in self.log.lines() {
                            ui.label(RichText::new(l).monospace());
                        }
                    });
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
        egui::Panel::top("header")
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .show(ui, |ui| self.header(ui));
        egui::CentralPanel::no_frame().show(ui, |ui| {
            theme::paint_backdrop(ui, ui.max_rect());
            egui::Frame::new()
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(theme::SURFACE)
                        .stroke(Stroke::new(2.0, theme::BORDER))
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 2.0;
                            self.status_panel(ui, &status);
                        });
                    ui.add_space(12.0);
                    self.notice_ui(ui);
                    let overflow = match self.tab {
                        Tab::Setup => {
                            // Scrolls only on a screen too short for it (see fit_window).
                            let out = egui::ScrollArea::vertical()
                                .auto_shrink(false)
                                .show(ui, |ui| self.setup_tab(ui, &status));
                            out.content_size.y - out.inner_rect.height()
                        }
                        Tab::Filters => {
                            egui::ScrollArea::vertical()
                                .auto_shrink(false)
                                .show(ui, |ui| self.filters_tab(ui));
                            0.0
                        }
                        Tab::TeamTrials => {
                            self.team_trials_tab(ui, &status);
                            0.0
                        }
                        Tab::Log => {
                            self.log_tab(ui);
                            0.0
                        }
                    };
                    self.fit_window(ui.ctx(), overflow);
                });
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

/// A switch with a label; true when flipped.
fn toggle(ui: &mut egui::Ui, on: &mut bool, label: &str) -> bool {
    ui.horizontal(|ui| {
        let changed = theme::switch(ui, on).changed();
        let flipped = ui
            .add(egui::Label::new(label).sense(Sense::click()))
            .clicked();
        if flipped {
            *on = !*on;
        }
        changed || flipped
    })
    .inner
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

/// A random id in UUID v4 form, like UmaGluer's `crypto.randomUUID()`.
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = [0u8; 16];
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        // RandomState is seeded from the OS per instance.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_usize(i);
        h.write_u128(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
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

    #[test]
    fn ids_look_like_uuids() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(a.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    }
}
