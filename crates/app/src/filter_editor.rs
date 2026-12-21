//! Making filters in the window, as UmaGluer's "Filters" dialog does: a name, an optional
//! affinity minimum, and spark conditions added up over the veteran and its parents ("total")
//! or on the veteran alone. The filter is saved in UmaGluer's format, so it exports to UmaGluer
//! as is.

use eframe::egui::{self, Color32, RichText, Ui};
use uma_core::model::{BlueSpark, PinkSpark, WhiteKey};
use uma_core::{Catalog, Condition, Filter, Scope, SparkCondition, SparkTarget};

use crate::theme::{self, Btn};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Blue,
    Pink,
    Skill,
    Race,
    Scenario,
}

impl Kind {
    const ALL: [Kind; 5] = [
        Kind::Blue,
        Kind::Pink,
        Kind::Skill,
        Kind::Race,
        Kind::Scenario,
    ];

    fn tag(self) -> &'static str {
        match self {
            Kind::Blue => "Blue",
            Kind::Pink => "Pink",
            Kind::Skill => "Skill",
            Kind::Race => "Race",
            Kind::Scenario => "Scenario",
        }
    }

    fn color(self) -> Color32 {
        match self {
            Kind::Blue => theme::SPARK_BLUE,
            Kind::Pink => theme::SPARK_PINK,
            _ => theme::SPARK_WHITE,
        }
    }

    fn search_hint(self) -> &'static str {
        match self {
            Kind::Blue | Kind::Pink => "Choose…",
            Kind::Skill => "Search skills…",
            Kind::Race => "Search G1 races…",
            Kind::Scenario => "Search scenarios…",
        }
    }

    /// What the picker offers: (label, detail).
    fn options(self, c: &Catalog) -> Vec<(String, String)> {
        match self {
            Kind::Blue => BlueSpark::ALL
                .iter()
                .map(|b| (b.label().to_owned(), String::new()))
                .collect(),
            Kind::Pink => PinkSpark::ALL
                .iter()
                .map(|p| (p.label().to_owned(), String::new()))
                .collect(),
            Kind::Skill => c
                .white_skills
                .iter()
                .map(|s| (s.name.clone(), String::new()))
                .collect(),
            Kind::Race => c
                .races
                .iter()
                .map(|r| (r.name.clone(), r.detail.clone()))
                .collect(),
            Kind::Scenario => c
                .scenarios
                .iter()
                .map(|s| (s.name.clone(), String::new()))
                .collect(),
        }
    }

    fn target(self, c: &Catalog, i: usize) -> Option<SparkTarget> {
        Some(match self {
            Kind::Blue => SparkTarget::Blue(*BlueSpark::ALL.get(i)?),
            Kind::Pink => SparkTarget::Pink(*PinkSpark::ALL.get(i)?),
            Kind::Skill => SparkTarget::White(WhiteKey::Skill(c.white_skills.get(i)?.id)),
            Kind::Race => SparkTarget::White(WhiteKey::Race(c.races.get(i)?.name.clone())),
            Kind::Scenario => SparkTarget::White(WhiteKey::Scenario(c.scenarios.get(i)?.id)),
        })
    }
}

/// One spark condition being made.
struct Row {
    id: u64,
    kind: Kind,
    scope: Scope,
    pick: Option<usize>,
    stars: i64,
    search: Search,
}

/// The new-filter form.
pub struct Builder {
    pub name: String,
    /// Minimum affinity as typed; empty = no affinity condition.
    affinity: String,
    include_targets: bool,
    rows: Vec<Row>,
    next_row: u64,
    pub error: Option<String>,
}

impl Builder {
    pub fn new(has_targets: bool) -> Self {
        Self {
            name: String::new(),
            affinity: String::new(),
            include_targets: has_targets,
            rows: Vec::new(),
            next_row: 0,
            error: None,
        }
    }

    fn add_row(&mut self, kind: Kind, scope: Scope) {
        self.rows.push(Row {
            id: self.next_row,
            kind,
            scope,
            pick: None,
            stars: 1,
            search: Search::default(),
        });
        self.next_row += 1;
    }

    /// The filter, or what's missing. `id` is used when it's valid.
    pub fn build(&self, catalog: &Catalog, id: String) -> Result<Filter, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Give the filter a name.".into());
        }
        let mut conditions = Vec::new();
        let affinity = self.affinity.trim();
        if !affinity.is_empty() {
            let value = affinity
                .parse::<u32>()
                .map_err(|_| "Affinity must be a whole number (or empty to skip it).")?;
            conditions.push(Condition::Affinity {
                value: f64::from(value),
                include_targets: self.include_targets,
            });
        }
        for scope in [Scope::Total, Scope::Veteran] {
            for r in self.rows.iter().filter(|r| r.scope == scope) {
                let target = r
                    .pick
                    .and_then(|i| r.kind.target(catalog, i))
                    .ok_or_else(|| {
                        format!(
                            "Choose the {} spark of every condition.",
                            r.kind.tag().to_lowercase()
                        )
                    })?;
                conditions.push(Condition::Spark(SparkCondition {
                    scope,
                    target,
                    stars: r.stars.clamp(1, scope.max_stars()),
                }));
            }
        }
        if conditions.is_empty() {
            return Err("Add at least one condition: an affinity value or a spark.".into());
        }
        Ok(Filter {
            id,
            name: name.chars().take(60).collect(),
            active: true,
            conditions,
        })
    }

    pub fn ui(&mut self, ui: &mut Ui, catalog: &Catalog) {
        ui.label(theme::bold_text("Filter name", 13.5));
        ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .hint_text("e.g. Keep speed parents")
                .char_limit(60)
                .desired_width(f32::INFINITY),
        );
        ui.add_space(8.0);

        scope_box(ui, "Affinity", |ui| {
            ui.horizontal(|ui| {
                ui.label("Affinity at least");
                ui.add(
                    egui::TextEdit::singleline(&mut self.affinity)
                        .hint_text("Any")
                        .desired_width(70.0),
                );
            });
            ui.checkbox(
                &mut self.include_targets,
                "Include target trainees’ affinity",
            );
            theme::hint(
                ui,
                "Off: only the G1 bonus (G1 races won by both the veteran and a parent). On: the \
                 best affinity over your target trainees. Leave the value empty to skip affinity.",
            );
        });

        for (scope, title, hint) in [
            (
                Scope::Total,
                "Total — veteran and both parents",
                "Minimum stars of the spark added up over all three umamusume (up to 9).",
            ),
            (
                Scope::Veteran,
                "Veteran only",
                "Minimum stars of the spark on the veteran itself, ignoring its parents.",
            ),
        ] {
            scope_box(ui, title, |ui| {
                theme::hint(ui, hint);
                let mut remove = None;
                for row in self.rows.iter_mut().filter(|r| r.scope == scope) {
                    if row_ui(ui, catalog, row) {
                        remove = Some(row.id);
                    }
                    ui.add_space(2.0);
                }
                if let Some(id) = remove {
                    self.rows.retain(|r| r.id != id);
                }
                ui.horizontal_wrapped(|ui| {
                    for kind in Kind::ALL {
                        if theme::small_button(ui, Btn::Ghost, &format!("+ {} spark", kind.tag()))
                            .clicked()
                        {
                            self.add_row(kind, scope);
                            if let Some(r) = self.rows.last_mut() {
                                r.search.open = true;
                            }
                        }
                    }
                });
            });
        }
    }
}

fn scope_box(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .stroke(egui::Stroke::new(2.0, theme::BORDER))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(theme::bold_text(title, 14.0).color(theme::GREEN_700));
            add(ui);
        });
    ui.add_space(8.0);
}

/// One condition row; true when its × was clicked.
fn row_ui(ui: &mut Ui, catalog: &Catalog, row: &mut Row) -> bool {
    let mut remove = false;
    theme::tinted(ui, row.kind.color(), |ui| {
        ui.horizontal_wrapped(|ui| {
            theme::tag(ui, row.kind.tag(), row.kind.color());
            let options = row.kind.options(catalog);
            // Room for the tag, "at least", the stars and the ×, on one line.
            let width = (ui.available_width() - 280.0).clamp(120.0, 320.0);
            search_combo(
                ui,
                ("spark-pick", row.id),
                row.kind.search_hint(),
                &options,
                &mut row.pick,
                &mut row.search,
                width,
            );
            ui.label(RichText::new("at least").color(theme::MUTED).size(13.0));
            match row.scope {
                Scope::Veteran => {
                    theme::star_picker(ui, &mut row.stars, 3);
                }
                Scope::Total => {
                    ui.add(
                        egui::DragValue::new(&mut row.stars)
                            .range(1..=Scope::Total.max_stars())
                            .speed(0.05),
                    );
                    let (r, _) =
                        ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                    theme::paint_star(ui.painter(), r.center(), 18.0, true);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                remove = theme::close_button(ui, "Remove condition").clicked();
            });
        });
    });
    remove
}

/// A picker's search box state.
#[derive(Default)]
pub struct Search {
    pub query: String,
    /// Open the popup (and focus its search box) on the next frame.
    pub open: bool,
    focus: bool,
    /// The combo box has been drawn at least once.
    drawn: bool,
}

/// A combo box with a search field on top, for long lists (skills, races, trainees).
/// `options` are (label, detail); `pick` is an index into them.
pub fn search_combo(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug + Copy,
    hint: &str,
    options: &[(String, String)],
    pick: &mut Option<usize>,
    search: &mut Search,
    width: f32,
) -> bool {
    let selected = pick.and_then(|i| options.get(i)).map_or_else(
        || RichText::new(hint).color(theme::MUTED),
        |(l, _)| RichText::new(l.as_str()),
    );
    if search.open {
        // As ComboBox::from_id_salt derives its button id (the popup id comes from that).
        let button = ui.make_persistent_id(egui::IdSalt::new(id));
        // Only once the button has been drawn, and not while the click that asked for it is
        // still being handled (it would count as a click outside and close the popup).
        if !search.drawn || ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) {
            ui.ctx().request_repaint();
        } else {
            egui::Popup::open_id(ui.ctx(), button.with("popup"));
            search.open = false;
            search.focus = true;
        }
    }
    let mut changed = false;
    let resp = egui::ComboBox::from_id_salt(id)
        .width(width)
        .height(300.0)
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            ui.set_min_width(width.max(220.0));
            if options.len() > 12 {
                let te = ui.add(
                    egui::TextEdit::singleline(&mut search.query)
                        .hint_text("Type to search")
                        .desired_width(f32::INFINITY),
                );
                if search.focus {
                    te.request_focus();
                    search.focus = false;
                }
                ui.separator();
            }
            let q = search.query.to_lowercase();
            let mut shown = 0;
            for (i, (label, detail)) in options.iter().enumerate() {
                if !q.is_empty() && !label.to_lowercase().contains(&q) {
                    continue;
                }
                shown += 1;
                let mut job = egui::text::LayoutJob::default();
                RichText::new(label.as_str()).append_to(
                    &mut job,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
                if !detail.is_empty() {
                    RichText::new(format!("   {detail}"))
                        .color(theme::MUTED)
                        .size(12.0)
                        .append_to(
                            &mut job,
                            ui.style(),
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                }
                if ui.selectable_label(*pick == Some(i), job).clicked() {
                    *pick = Some(i);
                    changed = true;
                    search.query.clear();
                    ui.close();
                }
            }
            if shown == 0 {
                theme::hint(ui, "No match");
            }
        });
    search.drawn = true;
    if resp.inner.is_none() {
        search.focus = true;
    }
    changed
}
