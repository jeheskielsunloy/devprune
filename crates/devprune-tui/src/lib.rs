use anyhow::Result;
use chrono::Utc;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use devprune_core::config::Config;
use devprune_core::executor::{execute_clean, CleanOptions};
use devprune_core::format::{format_age, format_bytes};
use devprune_core::preset::{evaluate_artifact, PolicyDecision, PresetKind};
use devprune_core::provider::{Artifact, DiscoveryReport, ProviderId};
use devprune_core::providers::discover_all;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table, TableState,
};
use ratatui::Terminal;
use std::collections::HashSet;
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusPane {
    Providers,
    Artifacts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModalState {
    None,
    ConfirmClean,
    Filtering,
}

struct App {
    config: Config,
    preset: PresetKind,
    report: DiscoveryReport,
    selected_ids: HashSet<String>,
    provider_filter: Option<ProviderId>,
    provider_idx: usize,
    table_state: TableState,
    provider_state: ListState,
    focus: FocusPane,
    modal: ModalState,
    search_query: String,
    use_trash: bool,
    status_msg: String,
}

impl App {
    fn new(config: Config, preset: PresetKind) -> Self {
        let report = discover_all(&config, None);
        let mut app = Self {
            config,
            preset,
            report,
            selected_ids: HashSet::new(),
            provider_filter: None,
            provider_idx: 0,
            table_state: TableState::default(),
            provider_state: ListState::default(),
            focus: FocusPane::Artifacts,
            modal: ModalState::None,
            search_query: String::new(),
            use_trash: false,
            status_msg: "Ready. Press Space to toggle, 'a' select preset, 'c' clean, '?'/q quit."
                .into(),
        };
        app.provider_state.select(Some(0));
        app.apply_preset_selection();
        app.clamp_table_selection();
        app
    }

    fn apply_preset_selection(&mut self) {
        self.selected_ids.clear();
        let now = Utc::now();
        for art in &self.report.artifacts {
            if evaluate_artifact(art, self.preset, &self.config, now) == PolicyDecision::Recommended
            {
                self.selected_ids.insert(art.id.clone());
            }
        }
    }

    fn visible_artifacts(&self) -> Vec<&Artifact> {
        let q = self.search_query.trim().to_ascii_lowercase();
        self.report
            .artifacts
            .iter()
            .filter(|a| self.provider_filter.map_or(true, |p| a.provider == p))
            .filter(|a| {
                if q.is_empty() {
                    true
                } else {
                    a.name.to_ascii_lowercase().contains(&q)
                        || a.target_display.to_ascii_lowercase().contains(&q)
                }
            })
            .collect()
    }

    fn clamp_table_selection(&mut self) {
        let len = self.visible_artifacts().len();
        if len == 0 {
            self.table_state.select(None);
        } else {
            let cur = self.table_state.selected().unwrap_or(0);
            self.table_state.select(Some(cur.min(len - 1)));
        }
    }

    fn selected_artifacts(&self) -> Vec<&Artifact> {
        self.report
            .artifacts
            .iter()
            .filter(|a| self.selected_ids.contains(&a.id))
            .collect()
    }

    fn selected_total_bytes(&self) -> u64 {
        self.selected_artifacts().iter().map(|a| a.size_bytes).sum()
    }

    fn rescan(&mut self) {
        self.report = discover_all(&self.config, None);
        self.apply_preset_selection();
        self.clamp_table_selection();
        self.status_msg = format!(
            "Rescanned: {} artifacts ({})",
            self.report.artifacts.len(),
            format_bytes(self.report.total_bytes())
        );
    }

    fn set_preset(&mut self, preset: PresetKind) {
        self.preset = preset;
        self.apply_preset_selection();
        self.status_msg = format!("Preset: {} — {}", preset.label(), preset.description());
    }

    fn toggle_current_artifact(&mut self) {
        let id = {
            let visible = self.visible_artifacts();
            self.table_state
                .selected()
                .and_then(|idx| visible.get(idx))
                .map(|a| a.id.clone())
        };
        if let Some(id) = id {
            if !self.selected_ids.remove(&id) {
                self.selected_ids.insert(id);
            }
        }
    }

    fn execute_selected(&mut self) {
        let targets: Vec<Artifact> = self.selected_artifacts().into_iter().cloned().collect();
        let refs: Vec<&Artifact> = targets.iter().collect();
        let res = execute_clean(
            &refs,
            CleanOptions {
                dry_run: false,
                use_trash: self.use_trash,
            },
            |_, _, _| {},
        );
        let cleaned_ids: HashSet<String> = targets.iter().map(|a| a.id.clone()).collect();
        let err_count = res.errors.len();
        self.report
            .artifacts
            .retain(|a| !cleaned_ids.contains(&a.id) || res.errors.iter().any(|e| e.target == a.target_display));
        self.selected_ids.clear();
        self.clamp_table_selection();
        self.status_msg = if err_count == 0 {
            format!(
                "Cleaned {} items, freed {}",
                res.cleaned_count,
                format_bytes(res.freed_bytes)
            )
        } else {
            format!(
                "Cleaned {} items ({}), {} errors (first: {})",
                res.cleaned_count,
                format_bytes(res.freed_bytes),
                err_count,
                res.errors[0].message
            )
        };
    }
}

pub fn run_tui(config: Config, initial_preset: PresetKind) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(config, initial_preset);
    let res = event_loop(&mut terminal, &mut app);

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<()> {
    loop {
        terminal.draw(|f| draw_ui(f, app))?;

        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        match app.modal {
            ModalState::ConfirmClean => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    app.modal = ModalState::None;
                    app.execute_selected();
                }
                KeyCode::Char('n') | KeyCode::Esc => {
                    app.modal = ModalState::None;
                    app.status_msg = "Cleanup cancelled.".into();
                }
                _ => {}
            },
            ModalState::Filtering => match key.code {
                KeyCode::Enter | KeyCode::Esc => {
                    app.modal = ModalState::None;
                    app.clamp_table_selection();
                }
                KeyCode::Backspace => {
                    app.search_query.pop();
                    app.clamp_table_selection();
                }
                KeyCode::Char(c) => {
                    app.search_query.push(c);
                    app.clamp_table_selection();
                }
                _ => {}
            },
            ModalState::None => match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Char('1') => app.set_preset(PresetKind::Conservative),
                KeyCode::Char('2') => app.set_preset(PresetKind::Balanced),
                KeyCode::Char('3') => app.set_preset(PresetKind::Aggressive),
                KeyCode::Char('4') => app.set_preset(PresetKind::Manual),
                KeyCode::Tab => {
                    app.focus = match app.focus {
                        FocusPane::Providers => FocusPane::Artifacts,
                        FocusPane::Artifacts => FocusPane::Providers,
                    };
                }
                KeyCode::Char('/') => {
                    app.modal = ModalState::Filtering;
                }
                KeyCode::Char('r') => app.rescan(),
                KeyCode::Char('t') => {
                    app.use_trash = !app.use_trash;
                    app.status_msg = format!(
                        "Delete mode: {}",
                        if app.use_trash { "OS Trash" } else { "Permanent" }
                    );
                }
                KeyCode::Char(' ') => {
                    if app.focus == FocusPane::Artifacts {
                        app.toggle_current_artifact();
                    }
                }
                KeyCode::Char('a') => {
                    if app.preset == PresetKind::Manual {
                        let ids: Vec<String> =
                            app.visible_artifacts().iter().map(|a| a.id.clone()).collect();
                        app.selected_ids.extend(ids);
                    } else {
                        app.apply_preset_selection();
                    }
                }
                KeyCode::Char('n') => app.selected_ids.clear(),
                KeyCode::Char('c') => {
                    if !app.selected_ids.is_empty() {
                        app.modal = ModalState::ConfirmClean;
                    } else {
                        app.status_msg = "No artifacts selected.".into();
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => move_selection(app, 1),
                KeyCode::Up | KeyCode::Char('k') => move_selection(app, -1),
                _ => {}
            },
        }
    }
}

fn move_selection(app: &mut App, delta: isize) {
    match app.focus {
        FocusPane::Providers => {
            let total = 1 + ProviderId::all().len();
            let next = (app.provider_idx as isize + delta).clamp(0, total as isize - 1) as usize;
            app.provider_idx = next;
            app.provider_state.select(Some(next));
            app.provider_filter = if next == 0 {
                None
            } else {
                Some(ProviderId::all()[next - 1])
            };
            app.clamp_table_selection();
        }
        FocusPane::Artifacts => {
            let len = app.visible_artifacts().len();
            if len == 0 {
                return;
            }
            let cur = app.table_state.selected().unwrap_or(0) as isize;
            let next = (cur + delta).clamp(0, len as isize - 1) as usize;
            app.table_state.select(Some(next));
        }
    }
}

fn draw_ui(f: &mut ratatui::Frame, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(3),
        ])
        .split(f.area());

    // Top Header
    let preset_spans: Vec<Span> = PresetKind::all()
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            let active = *p == app.preset;
            let style = if active {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray)
            };
            vec![
                Span::styled(format!(" [{}]:{} ", i + 1, p.label()), style),
                Span::raw(" "),
            ]
        })
        .collect();

    let mut header_line = vec![Span::styled(
        " devprune ",
        Style::default()
            .fg(Color::Green)
            .add_modifier(Modifier::BOLD),
    )];
    header_line.extend(preset_spans);
    header_line.push(Span::raw(format!(
        "| Found: {} | Selected: {} ({}) | Mode: {}",
        format_bytes(app.report.total_bytes()),
        app.selected_ids.len(),
        format_bytes(app.selected_total_bytes()),
        if app.use_trash { "Trash" } else { "Permanent" }
    )));

    let header = Paragraph::new(Line::from(header_line)).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Presets & Summary "),
    );
    f.render_widget(header, chunks[0]);

    // Body: Left providers + Right artifacts
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(24), Constraint::Min(40)])
        .split(chunks[1]);

    let mut provider_items = vec![ListItem::new(format!(
        "All ({})",
        format_bytes(app.report.total_bytes())
    ))];
    for p in ProviderId::all() {
        let sum: u64 = app
            .report
            .artifacts
            .iter()
            .filter(|a| a.provider == *p)
            .map(|a| a.size_bytes)
            .sum();
        provider_items.push(ListItem::new(format!(
            "{} ({})",
            p.display_name(),
            format_bytes(sum)
        )));
    }

    let prov_border = if app.focus == FocusPane::Providers {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default()
    };
    let providers_list = List::new(provider_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(prov_border)
                .title(" Providers "),
        )
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        );
    f.render_stateful_widget(providers_list, body[0], &mut app.provider_state);

    // Artifacts Table
    let now = Utc::now();
    let visible = app.visible_artifacts();
    let rows: Vec<Row> = visible
        .iter()
        .map(|art| {
            let checked = if app.selected_ids.contains(&art.id) {
                "[x]"
            } else {
                "[ ]"
            };
            let policy = evaluate_artifact(art, app.preset, &app.config, now);
            let policy_label = match policy {
                PolicyDecision::Recommended => "rec",
                PolicyDecision::Optional => "opt",
                PolicyDecision::Protected => "prot",
            };
            let row_style = match policy {
                PolicyDecision::Protected => Style::default().fg(Color::DarkGray),
                PolicyDecision::Recommended => Style::default().fg(Color::White),
                PolicyDecision::Optional => Style::default().fg(Color::Gray),
            };
            Row::new(vec![
                Cell::from(checked),
                Cell::from(art.provider.display_name()),
                Cell::from(art.name.clone()),
                Cell::from(art.kind.label()),
                Cell::from(format_bytes(art.size_bytes)),
                Cell::from(format_age(art.last_active, now)),
                Cell::from(format!("{}/{}", policy_label, art.risk.label())),
            ])
            .style(row_style)
        })
        .collect();

    let art_border = if app.focus == FocusPane::Artifacts {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default()
    };
    let title = if app.search_query.is_empty() {
        " Artifacts ".to_string()
    } else {
        format!(" Artifacts (filter: `{}`) ", app.search_query)
    };
    let table = Table::new(
        rows,
        [
            Constraint::Length(4),
            Constraint::Length(9),
            Constraint::Min(24),
            Constraint::Length(16),
            Constraint::Length(10),
            Constraint::Length(8),
            Constraint::Length(12),
        ],
    )
    .header(
        Row::new(["Sel", "Tool", "Artifact", "Kind", "Size", "Age", "Policy/Risk"]).style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(art_border)
            .title(title),
    )
    .row_highlight_style(Style::default().bg(Color::Blue).fg(Color::White));

    f.render_stateful_widget(table, body[1], &mut app.table_state);

    // Footer
    let footer_text = match app.modal {
        ModalState::Filtering => format!("Filter: {}_ (Enter/Esc to finish)", app.search_query),
        _ => format!(
            "{} | Keys: Tab pane | Space toggle | a preset-all | n none | / filter | t trash | r rescan | c clean | q quit",
            app.status_msg
        ),
    };
    let footer = Paragraph::new(footer_text).block(Block::default().borders(Borders::ALL));
    f.render_widget(footer, chunks[2]);

    // Confirm Modal
    if app.modal == ModalState::ConfirmClean {
        let area = centered_rect(56, 30, f.area());
        f.render_widget(Clear, area);
        let msg = format!(
            "\nClean {} selected artifact(s)?\nTotal size: {}\nMode: {}\n\nPress [y] or [Enter] to confirm, [n] or [Esc] to cancel.",
            app.selected_ids.len(),
            format_bytes(app.selected_total_bytes()),
            if app.use_trash {
                "Move to OS Trash"
            } else {
                "Permanent Delete"
            }
        );
        let modal = Paragraph::new(msg).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Red))
                .title(" Confirm Cleanup "),
        );
        f.render_widget(modal, area);
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vert[1])[1]
}
