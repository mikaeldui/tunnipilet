//! A colourful, interactive dashboard for Tallinn's public transport feeds.

use std::{
    error::Error,
    future::Future,
    io::{self, stdout},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, Wrap},
};
use tunnipilet::{Client, Departures, Stop, Vehicle, VehicleType};

const VEHICLE_REFRESH: Duration = Duration::from_secs(10);
const DEPARTURE_REFRESH: Duration = Duration::from_secs(15);

enum Update {
    Stops(Result<Vec<Stop>, String>),
    Vehicles(Result<Vec<Vehicle>, String>),
    Departures(u64, Result<Departures, String>),
    Gtfs(Result<Schedule, String>),
}

struct ScheduledRoute {
    id: String,
    short_name: String,
    long_name: String,
    mode: String,
}

struct Schedule {
    status: String,
    routes: Vec<ScheduledRoute>,
}

impl Schedule {
    fn from_gtfs(gtfs: tunnipilet::gtfs_structures::Gtfs) -> Self {
        let status = format!(
            "GTFS  {} stops · {} routes · {} trips",
            gtfs.stops.len(),
            gtfs.routes.len(),
            gtfs.trips.len()
        );
        let mut routes: Vec<_> = gtfs
            .routes
            .into_values()
            .map(|route| ScheduledRoute {
                id: route.id,
                short_name: route.short_name.unwrap_or_default(),
                long_name: route.long_name.unwrap_or_default(),
                mode: format!("{:?}", route.route_type),
            })
            .collect();
        routes.sort_by(|a, b| {
            a.short_name
                .cmp(&b.short_name)
                .then_with(|| a.id.cmp(&b.id))
        });
        Self { status, routes }
    }
}

async fn fetch<T>(
    request: impl Future<Output = Result<T, tunnipilet::Error>>,
    timeout: Duration,
) -> Result<T, String> {
    tokio::time::timeout(timeout, request)
        .await
        .map_err(|_| "request timed out".to_string())?
        .map_err(|error| error.to_string())
}

struct App {
    client: Client,
    tx: Sender<Update>,
    rx: Receiver<Update>,
    stops: Vec<Stop>,
    vehicles: Vec<Vehicle>,
    departures: Option<Departures>,
    selected: usize,
    query: String,
    searching: bool,
    board: bool,
    location: Option<(f64, f64)>,
    stops_status: String,
    vehicles_status: String,
    departure_status: String,
    gtfs_status: String,
    schedule: Option<Schedule>,
    catalog: bool,
    route_query: String,
    route_selected: usize,
    pending_stop: Option<u64>,
    departure_task: Option<tokio::task::JoinHandle<()>>,
    request_id: u64,
    selection_changed_at: Instant,
    last_departure_request: Option<Instant>,
    last_vehicle_request: Instant,
    vehicle_pending: bool,
    stops_pending: bool,
    gtfs_pending: bool,
}

impl App {
    fn new(location: Option<(f64, f64)>) -> Self {
        let client = Client::new();
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            client,
            tx,
            rx,
            stops: Vec::new(),
            vehicles: Vec::new(),
            departures: None,
            selected: 0,
            query: String::new(),
            searching: false,
            board: false,
            location,
            stops_status: "Loading stops...".into(),
            vehicles_status: "Loading vehicles...".into(),
            departure_status: "Select a stop".into(),
            gtfs_status: "Loading GTFS schedule...".into(),
            schedule: None,
            catalog: false,
            route_query: String::new(),
            route_selected: 0,
            pending_stop: None,
            departure_task: None,
            request_id: 0,
            selection_changed_at: Instant::now(),
            last_departure_request: None,
            last_vehicle_request: Instant::now(),
            vehicle_pending: false,
            stops_pending: false,
            gtfs_pending: false,
        };
        app.fetch_stops();
        app.fetch_gtfs();
        app.fetch_vehicles();
        app
    }

    fn fetch_stops(&mut self) {
        if self.stops_pending {
            return;
        }
        self.stops_pending = true;
        self.stops_status = "Loading stops...".into();
        let client = self.client.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Update::Stops(
                fetch(client.stops(), Duration::from_secs(30)).await,
            ));
        });
    }

    fn fetch_gtfs(&mut self) {
        if self.gtfs_pending {
            return;
        }
        self.gtfs_pending = true;
        self.gtfs_status = "Loading GTFS schedule...".into();
        let client = self.client.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = fetch(client.gtfs(), Duration::from_secs(120))
                .await
                .map(Schedule::from_gtfs);
            let _ = tx.send(Update::Gtfs(result));
        });
    }

    fn filtered_stops(&self) -> Vec<usize> {
        let query = self.query.to_lowercase();
        let mut indices: Vec<_> = self
            .stops
            .iter()
            .enumerate()
            .filter(|(_, stop)| {
                stop.siri_id.is_some()
                    && (stop.name.to_lowercase().contains(&query)
                        || stop.id.to_lowercase().contains(&query)
                        || stop.siri_id.as_deref().unwrap_or("").contains(&query))
            })
            .map(|(index, _)| index)
            .collect();
        if let Some(location) = self.location {
            indices.sort_by(|&a, &b| {
                stop_distance(&self.stops[a], location)
                    .unwrap_or(f64::INFINITY)
                    .total_cmp(&stop_distance(&self.stops[b], location).unwrap_or(f64::INFINITY))
                    .then_with(|| self.stops[a].name.cmp(&self.stops[b].name))
            });
        } else {
            indices.sort_by(|&a, &b| self.stops[a].name.cmp(&self.stops[b].name));
        }
        indices
    }

    fn selected_stop(&self) -> Option<&Stop> {
        self.filtered_stops()
            .get(self.selected)
            .map(|&i| &self.stops[i])
    }

    fn filtered_routes(&self) -> Vec<&ScheduledRoute> {
        let query = self.route_query.to_lowercase();
        self.schedule
            .iter()
            .flat_map(|schedule| &schedule.routes)
            .filter(|route| {
                route.id.to_lowercase().contains(&query)
                    || route.short_name.to_lowercase().contains(&query)
                    || route.long_name.to_lowercase().contains(&query)
                    || route.mode.to_lowercase().contains(&query)
            })
            .collect()
    }

    fn selection_changed(&mut self) {
        if let Some(task) = self.departure_task.take() {
            task.abort();
        }
        self.departures = None;
        self.pending_stop = None;
        self.last_departure_request = None;
        self.selection_changed_at = Instant::now();
        self.departure_status = "Select a stop".into();
    }

    fn fetch_vehicles(&mut self) {
        if self.vehicle_pending {
            return;
        }
        self.vehicle_pending = true;
        self.last_vehicle_request = Instant::now();
        let client = self.client.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Update::Vehicles(
                fetch(client.vehicles(), Duration::from_secs(30)).await,
            ));
        });
    }

    fn fetch_departures(&mut self) {
        let Some(id) = self.selected_stop().and_then(|stop| stop.siri_id.clone()) else {
            return;
        };
        if self.pending_stop.is_some() {
            return;
        }
        self.request_id = self.request_id.wrapping_add(1);
        let request_id = self.request_id;
        self.pending_stop = Some(request_id);
        self.last_departure_request = Some(Instant::now());
        if self.departures.is_none() {
            self.departure_status = "Loading departures...".into();
        }
        let client = self.client.clone();
        let tx = self.tx.clone();
        self.departure_task = Some(tokio::spawn(async move {
            let result = fetch(client.departures(&id), Duration::from_secs(30)).await;
            let _ = tx.send(Update::Departures(request_id, result));
        }));
    }

    fn tick(&mut self) {
        while let Ok(update) = self.rx.try_recv() {
            match update {
                Update::Stops(Ok(stops)) => {
                    self.stops_pending = false;
                    self.stops_status = format!("{} stops", stops.len());
                    self.stops = stops;
                    self.selected = 0;
                    self.selection_changed();
                }
                Update::Stops(Err(error)) => {
                    self.stops_pending = false;
                    self.stops_status = format!("Stops: {error}");
                }
                Update::Vehicles(result) => {
                    self.vehicle_pending = false;
                    match result {
                        Ok(vehicles) => {
                            self.vehicles_status = format!("{} live vehicles", vehicles.len());
                            self.vehicles = vehicles;
                        }
                        Err(error) => {
                            self.vehicles_status = format!("Vehicles (last snapshot): {error}")
                        }
                    }
                }
                Update::Gtfs(result) => {
                    self.gtfs_pending = false;
                    match result {
                        Ok(schedule) => {
                            self.gtfs_status = schedule.status.clone();
                            self.schedule = Some(schedule);
                            self.route_selected = 0;
                        }
                        Err(error) => self.gtfs_status = format!("GTFS: {error}"),
                    }
                }
                Update::Departures(id, result) => {
                    if self.pending_stop != Some(id) {
                        continue;
                    }
                    self.pending_stop = None;
                    self.departure_task = None;
                    match result {
                        Ok(mut departures) => {
                            departures
                                .departures
                                .sort_by_key(|d| d.seconds_until_departure);
                            self.departure_status =
                                format!("Updated · feed {}", departures.version);
                            self.departures = Some(departures);
                        }
                        Err(error) => {
                            self.departure_status = format!("Departures (last snapshot): {error}")
                        }
                    }
                }
            }
        }
        if self.last_vehicle_request.elapsed() >= VEHICLE_REFRESH {
            self.fetch_vehicles();
        }
        if self.selection_changed_at.elapsed() >= Duration::from_millis(300)
            && self
                .last_departure_request
                .is_none_or(|t| t.elapsed() >= DEPARTURE_REFRESH)
        {
            self.fetch_departures();
        }
    }

    fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        if modifiers.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('c') {
            return true;
        }
        if self.searching {
            if self.catalog {
                match code {
                    KeyCode::Esc | KeyCode::Enter => self.searching = false,
                    KeyCode::Backspace => {
                        self.route_query.pop();
                        self.route_selected = 0;
                    }
                    KeyCode::Char(c)
                        if !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        self.route_query.push(c);
                        self.route_selected = 0;
                    }
                    _ => {}
                }
                return false;
            }
            match code {
                KeyCode::Esc | KeyCode::Enter => self.searching = false,
                KeyCode::Backspace => {
                    self.query.pop();
                    self.selected = 0;
                    self.selection_changed();
                }
                KeyCode::Char(c)
                    if !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.query.push(c);
                    self.selected = 0;
                    self.selection_changed();
                }
                _ => {}
            }
            return false;
        }
        match code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('/') => self.searching = true,
            KeyCode::Char('g') => {
                self.catalog = !self.catalog;
                self.board = false;
            }
            KeyCode::Char('b') | KeyCode::Enter if !self.catalog => self.board = !self.board,
            KeyCode::Esc if self.catalog => self.catalog = false,
            KeyCode::Esc if self.board => self.board = false,
            KeyCode::Char('r') => {
                if self.stops.is_empty() {
                    self.fetch_stops();
                }
                if self.gtfs_status.starts_with("GTFS:") {
                    self.fetch_gtfs();
                }
                if self.last_vehicle_request.elapsed() >= Duration::from_secs(5) {
                    self.fetch_vehicles();
                }
                self.fetch_departures();
            }
            KeyCode::Down | KeyCode::Char('j') if self.catalog => {
                if self.route_selected + 1 < self.filtered_routes().len() {
                    self.route_selected += 1;
                }
            }
            KeyCode::Up | KeyCode::Char('k') if self.catalog && self.route_selected > 0 => {
                self.route_selected -= 1;
            }
            KeyCode::Down | KeyCode::Char('j') if !self.board => {
                let count = self.filtered_stops().len();
                if self.selected + 1 < count {
                    self.selected += 1;
                    self.selection_changed();
                }
            }
            KeyCode::Up | KeyCode::Char('k') if !self.board && self.selected > 0 => {
                self.selected -= 1;
                self.selection_changed();
            }
            _ => {}
        }
        false
    }
}

fn distance_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b.1 - a.1).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().min(1.0).asin()
}

fn stop_distance(stop: &Stop, location: (f64, f64)) -> Option<f64> {
    Some(distance_m((stop.latitude?, stop.longitude?), location))
}

fn distance_label(metres: f64) -> String {
    if metres < 1000.0 {
        format!("{metres:.0} m")
    } else {
        format!("{:.1} km", metres / 1000.0)
    }
}

fn minutes(seconds: i32) -> String {
    if seconds <= 0 {
        "DUE".into()
    } else {
        format!("{} min", (i64::from(seconds) + 59) / 60)
    }
}

fn clock(seconds: i32) -> String {
    if seconds < 0 {
        return "—".into();
    }
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

fn mode_color(mode: &VehicleType) -> Color {
    match mode {
        VehicleType::Bus => Color::Cyan,
        VehicleType::Tram => Color::Magenta,
        VehicleType::Trolleybus => Color::Green,
        VehicleType::NightBus => Color::Blue,
        VehicleType::Other(_) => Color::Yellow,
    }
}

fn panel(title: impl Into<Line<'static>>, color: Color) -> Block<'static> {
    Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(color))
}

fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(Color::Rgb(10, 15, 30)).fg(Color::White)),
        area,
    );
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(4),
        ])
        .split(area);
    let header = Line::from(vec![
        Span::styled(
            " TUNNIPILET ",
            Style::default().fg(Color::Black).bg(Color::Cyan).bold(),
        ),
        Span::styled(
            "  TALLINN  /  LIVE TRANSIT",
            Style::default().fg(Color::White).bold(),
        ),
        Span::styled(
            if app.catalog {
                "  ◆ GTFS ROUTES"
            } else if app.board {
                "  ◆ DEPARTURE BOARD"
            } else {
                "  ◆ EXPLORER"
            },
            Style::default().fg(Color::Yellow),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(header).block(panel(" ◆ ", Color::Cyan)),
        rows[0],
    );
    if app.catalog {
        draw_routes(frame, rows[1], app);
    } else if app.board {
        draw_departures(frame, rows[1], app, true);
    } else {
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(35), Constraint::Percentage(65)])
            .split(rows[1]);
        draw_stops(frame, columns[0], app);
        let right = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(columns[1]);
        draw_departures(frame, right[0], app, false);
        draw_vehicles(frame, right[1], app);
    }
    let help = if app.searching {
        "Type to filter · Enter/Esc finish · Ctrl-C quit"
    } else if app.catalog {
        "/ search routes · ↑↓ scroll · G / Esc explorer · Q quit"
    } else if app.board {
        "B / Enter / Esc explorer · G routes · R refresh · Q quit"
    } else {
        "/ search · ↑↓ select · B board · G routes · R refresh · Q quit"
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(help, Style::default().fg(Color::Yellow))),
            Line::from(Span::styled(
                format!("{}  |  {}", app.vehicles_status, app.gtfs_status),
                Style::default().fg(Color::DarkGray),
            )),
        ])
        .block(panel(" CONTROLS ", Color::Blue)),
        rows[2],
    );
}

fn draw_routes(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(area);
    frame.render_widget(
        Paragraph::new(format!(
            "{}{}",
            app.route_query,
            if app.searching { "▏" } else { "" }
        ))
        .style(Style::default().fg(Color::Yellow))
        .block(panel(" SEARCH STATIC ROUTES / ", Color::Yellow)),
        chunks[0],
    );
    let routes = app.filtered_routes();
    let title = format!(
        " GTFS ROUTES · {} matches · not a live service list ",
        routes.len()
    );
    if app.schedule.is_none() {
        frame.render_widget(
            Paragraph::new(app.gtfs_status.as_str())
                .wrap(Wrap { trim: true })
                .block(panel(title, Color::Magenta)),
            chunks[1],
        );
        return;
    }
    let items = routes.iter().map(|route| {
        ListItem::new(Line::from(vec![
            Span::styled(
                format!(" {:<6} ", route.short_name),
                Style::default().fg(Color::Black).bg(Color::Cyan).bold(),
            ),
            Span::raw(format!("  {}  ", route.long_name)),
            Span::styled(
                format!("{} · #{}", route.mode, route.id),
                Style::default().fg(Color::DarkGray),
            ),
        ]))
    });
    let mut state =
        ListState::default().with_selected((!routes.is_empty()).then_some(app.route_selected));
    frame.render_stateful_widget(
        List::new(items)
            .block(panel(title, Color::Magenta))
            .highlight_style(
                Style::default()
                    .bg(Color::Rgb(45, 35, 75))
                    .fg(Color::White)
                    .bold(),
            )
            .highlight_symbol("❯ "),
        chunks[1],
        &mut state,
    );
}

fn draw_stops(frame: &mut Frame, area: Rect, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(area);
    let search_title = if app.searching {
        " SEARCH • typing "
    } else {
        " SEARCH / "
    };
    frame.render_widget(
        Paragraph::new(format!(
            "{}{}",
            app.query,
            if app.searching { "▏" } else { "" }
        ))
        .style(Style::default().fg(Color::Yellow))
        .block(panel(search_title, Color::Yellow)),
        chunks[0],
    );
    let indices = app.filtered_stops();
    let items: Vec<_> = indices
        .iter()
        .map(|&i| {
            let stop = &app.stops[i];
            let distance = app
                .location
                .and_then(|location| stop_distance(stop, location))
                .map(|m| format!("  {}", distance_label(m)))
                .unwrap_or_default();
            ListItem::new(Line::from(vec![
                Span::styled("● ", Style::default().fg(Color::Cyan)),
                Span::raw(format!("{}{}", stop.name, distance)),
                Span::styled(
                    format!("  #{}", stop.siri_id.as_deref().unwrap_or("")),
                    Style::default().fg(Color::DarkGray),
                ),
            ]))
        })
        .collect();
    let title = format!(" STOPS · {} · {} ", indices.len(), app.stops_status);
    let mut state =
        ListState::default().with_selected((!indices.is_empty()).then_some(app.selected));
    frame.render_stateful_widget(
        List::new(items)
            .block(panel(title, Color::Cyan))
            .highlight_style(
                Style::default()
                    .bg(Color::Rgb(25, 70, 90))
                    .fg(Color::White)
                    .bold(),
            )
            .highlight_symbol("❯ "),
        chunks[1],
        &mut state,
    );
}

fn draw_departures(frame: &mut Frame, area: Rect, app: &App, board: bool) {
    let title = app
        .selected_stop()
        .map(|s| format!(" {} · LIVE DEPARTURES ", s.name))
        .unwrap_or_else(|| " LIVE DEPARTURES ".into());
    let block = panel(title, if board { Color::Yellow } else { Color::Magenta });
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);
    if let Some(data) = &app.departures {
        let rows = data.departures.iter().map(|d| {
            let time = d
                .expected_time_seconds
                .or(d.scheduled_time_seconds)
                .map(clock)
                .unwrap_or_else(|| "—".into());
            let access = if d.accessibility.as_deref() == Some("Z") {
                " ♿"
            } else {
                ""
            };
            Row::new(vec![
                Cell::from(d.line.clone())
                    .style(Style::default().fg(mode_color(&d.vehicle_type)).bold()),
                Cell::from(format!("{}{access}", d.destination)),
                Cell::from(time).style(Style::default().fg(Color::White)),
                Cell::from(minutes(d.seconds_until_departure))
                    .style(Style::default().fg(Color::Yellow).bold()),
            ])
            .height(if board { 2 } else { 1 })
        });
        let table = Table::new(
            rows,
            [
                Constraint::Length(7),
                Constraint::Min(8),
                Constraint::Length(8),
                Constraint::Length(8),
            ],
        )
        .header(
            Row::new(vec!["LINE", "DESTINATION", "TIME", "IN"]).style(
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
        );
        frame.render_widget(table, chunks[0]);
        if data.departures.is_empty() {
            frame.render_widget(
                Paragraph::new("No upcoming departures")
                    .style(Style::default().fg(Color::DarkGray)),
                Rect {
                    y: chunks[0].y.saturating_add(1),
                    height: chunks[0].height.saturating_sub(1),
                    ..chunks[0]
                },
            );
        }
    } else {
        frame.render_widget(
            Paragraph::new(app.departure_status.as_str()).wrap(Wrap { trim: true }),
            chunks[0],
        );
    }
    let clock_text = app
        .departures
        .as_ref()
        .map(|d| format!(" · feed clock {}", clock(d.current_time_seconds as i32)))
        .unwrap_or_default();
    frame.render_widget(
        Paragraph::new(format!("{}{}", app.departure_status, clock_text))
            .style(Style::default().fg(Color::DarkGray)),
        chunks[1],
    );
}

fn draw_vehicles(frame: &mut Frame, area: Rect, app: &App) {
    let block = panel(
        " NEARBY VEHICLES · not matched to departures ",
        Color::Green,
    );
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(stop) = app.selected_stop() else {
        frame.render_widget(
            Paragraph::new("Select a stop to see nearby vehicles."),
            inner,
        );
        return;
    };
    let Some(location) = stop.latitude.zip(stop.longitude) else {
        frame.render_widget(
            Paragraph::new("No coordinates available for this stop."),
            inner,
        );
        return;
    };
    let mut vehicles: Vec<_> = app
        .vehicles
        .iter()
        .map(|v| (distance_m(location, (v.latitude, v.longitude)), v))
        .collect();
    vehicles.sort_by(|a, b| a.0.total_cmp(&b.0));
    if vehicles.is_empty() {
        frame.render_widget(
            Paragraph::new(app.vehicles_status.as_str())
                .style(Style::default().fg(Color::DarkGray)),
            inner,
        );
        return;
    }
    let items = vehicles.iter().map(|(distance, v)| {
        let speed = v
            .speed_kmh
            .map(|s| format!("{s} km/h"))
            .unwrap_or_else(|| "speed unknown".into());
        let bearing = v
            .bearing_degrees
            .map(|b| format!("{b}°"))
            .unwrap_or_else(|| "bearing unknown".into());
        ListItem::new(vec![
            Line::from(vec![
                Span::styled(
                    format!(" {} ", v.line),
                    Style::default()
                        .fg(Color::Black)
                        .bg(mode_color(&v.vehicle_type))
                        .bold(),
                ),
                Span::raw(format!("  {}  ", v.destination)),
                Span::styled(
                    format!("{} away", distance_label(*distance)),
                    Style::default().fg(Color::Green).bold(),
                ),
                Span::raw(format!("  {speed}")),
            ]),
            Line::styled(
                format!(
                    "  {:?} #{} · {:.5}, {:.5} · {} · access {} · {}",
                    v.vehicle_type,
                    v.vehicle_number,
                    v.latitude,
                    v.longitude,
                    bearing,
                    v.accessibility,
                    v.extra
                ),
                Style::default().fg(Color::DarkGray),
            ),
        ])
    });
    frame.render_widget(List::new(items), inner);
}

struct TerminalGuard;
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(stdout(), LeaveAlternateScreen);
    }
}

fn setup_terminal() -> io::Result<(DefaultTerminal, TerminalGuard)> {
    enable_raw_mode()?;
    let guard = TerminalGuard;
    execute!(stdout(), EnterAlternateScreen)?;
    let terminal = ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(stdout()))?;
    Ok((terminal, guard))
}

fn parse_location(args: impl Iterator<Item = String>) -> Result<Option<(f64, f64)>, String> {
    let args: Vec<_> = args.collect();
    if args.is_empty() {
        return Ok(None);
    }
    if args.len() != 3 || args[0] != "--location" {
        return Err("Usage: cargo run --example tallinn -- [--location LATITUDE LONGITUDE]".into());
    }
    let lat: f64 = args[1].parse().map_err(|_| "Invalid latitude")?;
    let lon: f64 = args[2].parse().map_err(|_| "Invalid longitude")?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err("Coordinates must be finite WGS84 latitude/longitude values".into());
    }
    Ok(Some((lat, lon)))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let location = parse_location(std::env::args().skip(1))?;
    let (mut terminal, _guard) = setup_terminal()?;
    let mut app = App::new(location);
    loop {
        app.tick();
        terminal.draw(|frame| draw(frame, &app))?;
        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
            && app.key(key.code, key.modifiers)
        {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_app() -> App {
        let (tx, rx) = mpsc::channel();
        let stops = tunnipilet::parse_stops(
            "ID;SiriID;Lat;Lng;Stops;Name\n1;100;5943700;2475360;;Viru\n2;200;5944700;2475360;;Balti jaam\n3;;0;0;;Group\n",
        )
        .unwrap();
        App {
            client: Client::new(),
            tx,
            rx,
            stops,
            vehicles: Vec::new(),
            departures: None,
            selected: 0,
            query: String::new(),
            searching: false,
            board: false,
            location: Some((59.437, 24.7536)),
            stops_status: "Ready".into(),
            vehicles_status: "Ready".into(),
            departure_status: "Ready".into(),
            gtfs_status: "Ready".into(),
            schedule: None,
            catalog: false,
            route_query: String::new(),
            route_selected: 0,
            pending_stop: None,
            departure_task: None,
            request_id: 0,
            selection_changed_at: Instant::now(),
            last_departure_request: Some(Instant::now()),
            last_vehicle_request: Instant::now(),
            vehicle_pending: false,
            stops_pending: false,
            gtfs_pending: false,
        }
    }

    #[test]
    fn distances_are_straight_line_and_symmetric() {
        let a = (59.437, 24.7536);
        let b = (59.447, 24.7536);
        assert_eq!(distance_m(a, a), 0.0);
        assert!((distance_m(a, b) - 1112.0).abs() < 5.0);
        assert!((distance_m(a, b) - distance_m(b, a)).abs() < 0.001);
    }

    #[test]
    fn validates_location_and_formats_feed_times() {
        assert_eq!(
            parse_location(["--location", "59.4", "24.7"].into_iter().map(String::from)).unwrap(),
            Some((59.4, 24.7))
        );
        assert!(parse_location(["--location", "NaN", "24"].into_iter().map(String::from)).is_err());
        assert!(parse_location(["--location", "91", "24"].into_iter().map(String::from)).is_err());
        assert_eq!(minutes(-1), "DUE");
        assert_eq!(minutes(61), "2 min");
        assert_eq!(clock(25 * 3600 + 60), "25:01");
    }

    #[test]
    fn search_and_distance_select_real_stops() {
        let mut app = fixture_app();
        assert_eq!(app.selected_stop().unwrap().name, "Viru");
        app.key(KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(app.selected_stop().unwrap().name, "Balti jaam");
        app.key(KeyCode::Char('/'), KeyModifiers::NONE);
        for ch in "viru".chars() {
            app.key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
        assert_eq!(app.filtered_stops().len(), 1);
        assert_eq!(app.selected_stop().unwrap().siri_id.as_deref(), Some("100"));
    }

    #[test]
    fn ignores_outdated_departures_and_renders_board() {
        let mut app = fixture_app();
        app.pending_stop = Some(2);
        let old = tunnipilet::parse_departures(
            "Transport,RouteNum,ExpectedTimeInSeconds,ScheduleTimeInSeconds,12028,v1\nstop,100\nbus,1,12100,12120,Old destination,72\n",
        ).unwrap();
        let current = tunnipilet::parse_departures(
            "Transport,RouteNum,ExpectedTimeInSeconds,ScheduleTimeInSeconds,12028,v2\nstop,100\nbus,5,12100,12120,Harbour,72\n",
        ).unwrap();
        app.tx.send(Update::Departures(1, Ok(old))).unwrap();
        app.tx.send(Update::Departures(2, Ok(current))).unwrap();
        app.tick();
        assert_eq!(app.departures.as_ref().unwrap().version, "v2");
        app.board = true;
        let backend = ratatui::backend::TestBackend::new(100, 25);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("Harbour"));
        assert!(text.contains("2 min"));
        assert!(!text.contains("Old destination"));
    }

    #[test]
    fn explorer_shows_both_status_lines_on_small_terminals() {
        let mut app = fixture_app();
        app.gtfs_status = "GTFS loaded".into();
        let backend = ratatui::backend::TestBackend::new(80, 20);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("GTFS loaded"));
        assert!(text.contains("search"));
    }

    #[test]
    fn route_catalog_filters_and_renders_schedule_data() {
        let mut app = fixture_app();
        app.schedule = Some(Schedule {
            status: "GTFS loaded".into(),
            routes: vec![
                ScheduledRoute {
                    id: "bus-5".into(),
                    short_name: "5".into(),
                    long_name: "Männiku - Metsakooli".into(),
                    mode: "Bus".into(),
                },
                ScheduledRoute {
                    id: "tram-1".into(),
                    short_name: "1".into(),
                    long_name: "Kopli - Kadriorg".into(),
                    mode: "Tram".into(),
                },
            ],
        });
        app.key(KeyCode::Char('g'), KeyModifiers::NONE);
        app.key(KeyCode::Char('/'), KeyModifiers::NONE);
        for ch in "kadri".chars() {
            app.key(KeyCode::Char(ch), KeyModifiers::NONE);
        }
        assert_eq!(app.filtered_routes().len(), 1);
        assert_eq!(app.filtered_routes()[0].id, "tram-1");
        let backend = ratatui::backend::TestBackend::new(100, 25);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &app)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("Kopli - Kadriorg"));
        assert!(!text.contains("Männiku - Metsakooli"));
    }

    #[tokio::test]
    #[ignore = "requires network access to Tallinn's services"]
    async fn live_gtfs_populates_route_catalog() {
        let schedule = Schedule::from_gtfs(Client::new().gtfs().await.unwrap());
        assert!(!schedule.routes.is_empty());
        assert!(
            schedule
                .routes
                .iter()
                .any(|route| !route.short_name.is_empty() && !route.long_name.is_empty())
        );
    }
}
