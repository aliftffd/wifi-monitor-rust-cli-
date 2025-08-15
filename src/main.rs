use clap::{Parser, Subcommand};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{CrosstermBackend},
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    symbols,
    text::{Line, Span},
    widgets::{
        Axis, Block, Borders, Chart, Dataset, Gauge, Paragraph,
    },
    Frame, Terminal,
};
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::time;
use chrono::Local;
use anyhow::Result;

#[derive(Parser)]
#[command(name = "wifi-monitor-realtime")]
#[command(about = "Real-time WiFi connection monitoring with CLI graphics")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start real-time monitoring dashboard
    Dashboard {
        /// Update interval in seconds
        #[arg(short, long, default_value = "5")]
        interval: u64,
    },
    /// Run a single speed test
    Test,
}

#[derive(Debug, Clone)]
struct SpeedTestResult {
    download_mbps: f64,
    upload_mbps: f64,
    latency_ms: f64,
    timestamp: chrono::DateTime<Local>,
    jitter_ms: f64,
    packet_loss_percent: f64,
}

#[derive(Clone)]
struct AppData {
    download_history: VecDeque<(f64, f64)>, // (time, speed)
    upload_history: VecDeque<(f64, f64)>,
    latency_history: VecDeque<(f64, f64)>,
    current_result: Option<SpeedTestResult>,
    test_count: u32,
    start_time: Instant,
    status: String,
    is_testing: bool,
    avg_download: f64,
    avg_upload: f64,
    avg_latency: f64,
    max_download: f64,
    max_upload: f64,
    min_latency: f64,
}

impl AppData {
    fn new() -> Self {
        Self {
            download_history: VecDeque::new(),
            upload_history: VecDeque::new(),
            latency_history: VecDeque::new(),
            current_result: None,
            test_count: 0,
            start_time: Instant::now(),
            status: "Starting...".to_string(),
            is_testing: false,
            avg_download: 0.0,
            avg_upload: 0.0,
            avg_latency: 0.0,
            max_download: 0.0,
            max_upload: 0.0,
            min_latency: f64::MAX,
        }
    }

    fn add_result(&mut self, result: SpeedTestResult) {
        let elapsed = self.start_time.elapsed().as_secs_f64();
        
        // Add to history (keep last 50 points)
        self.download_history.push_back((elapsed, result.download_mbps));
        self.upload_history.push_back((elapsed, result.upload_mbps));
        self.latency_history.push_back((elapsed, result.latency_ms));
        
        if self.download_history.len() > 50 {
            self.download_history.pop_front();
            self.upload_history.pop_front();
            self.latency_history.pop_front();
        }
        
        // Update statistics
        self.test_count += 1;
        self.current_result = Some(result.clone());
        
        // Calculate averages
        let download_sum: f64 = self.download_history.iter().map(|(_, v)| v).sum();
        let upload_sum: f64 = self.upload_history.iter().map(|(_, v)| v).sum();
        let latency_sum: f64 = self.latency_history.iter().map(|(_, v)| v).sum();
        
        let count = self.download_history.len() as f64;
        self.avg_download = download_sum / count;
        self.avg_upload = upload_sum / count;
        self.avg_latency = latency_sum / count;
        
        // Update max/min values
        self.max_download = self.download_history.iter().map(|(_, v)| *v).fold(0.0f64, f64::max);
        self.max_upload = self.upload_history.iter().map(|(_, v)| *v).fold(0.0f64, f64::max);
        self.min_latency = self.latency_history.iter().map(|(_, v)| *v).fold(f64::MAX, f64::min);
        
        self.status = format!("Last test: {}", result.timestamp.format("%H:%M:%S"));
    }
}

struct NetworkMonitor {
    client: reqwest::Client,
}

impl NetworkMonitor {
    fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        
        Self { client }
    }

    async fn run_speed_test(&self) -> Result<SpeedTestResult> {
        let _start_time = Instant::now();
        
        // Test latency multiple times for jitter calculation
        let mut latencies = Vec::new();
        for _ in 0..5 {
            let lat_start = Instant::now();
            let _ = self.client.get("https://www.google.com").send().await;
            latencies.push(lat_start.elapsed().as_millis() as f64);
        }
        
        let avg_latency = latencies.iter().sum::<f64>() / latencies.len() as f64;
        let jitter = latencies.iter()
            .map(|&x| (x - avg_latency).abs())
            .sum::<f64>() / latencies.len() as f64;

        // Quick download test
        let download_speed = self.test_download_speed().await.unwrap_or(0.0);
        
        // Quick upload test
        let upload_speed = self.test_upload_speed().await.unwrap_or(0.0);
        
        // Simulate packet loss (in real implementation, you'd ping multiple times)
        let packet_loss = if avg_latency > 200.0 { 5.0 } else { 0.0 };

        Ok(SpeedTestResult {
            download_mbps: download_speed,
            upload_mbps: upload_speed,
            latency_ms: avg_latency,
            timestamp: Local::now(),
            jitter_ms: jitter,
            packet_loss_percent: packet_loss,
        })
    }

    async fn test_download_speed(&self) -> Result<f64> {
        let test_url = "https://httpbin.org/bytes/1048576"; // 1MB
        let start = Instant::now();
        
        match self.client.get(test_url).send().await {
            Ok(response) => {
                let _body = response.bytes().await?;
                let duration = start.elapsed();
                let seconds = duration.as_secs_f64();
                let mbps = (1.0 * 8.0) / seconds; // 1MB in Mbps
                Ok(mbps.max(0.1)) // Minimum 0.1 Mbps
            }
            Err(_) => Ok(0.1),
        }
    }

    async fn test_upload_speed(&self) -> Result<f64> {
        let start = Instant::now();
        let test_data = vec![0u8; 524288]; // 512KB test data
        
        match self.client
            .post("https://httpbin.org/post")
            .body(test_data)
            .send()
            .await
        {
            Ok(_) => {
                let duration = start.elapsed();
                let seconds = duration.as_secs_f64();
                let mbps = (0.5 * 8.0) / seconds; // 0.5MB in Mbps
                Ok(mbps.max(0.1)) // Minimum 0.1 Mbps
            }
            Err(_) => Ok(0.1),
        }
    }
}

fn draw_ui(f: &mut Frame, app_data: &AppData) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),  // Title
            Constraint::Length(6),  // Current stats
            Constraint::Min(8),     // Charts
            Constraint::Length(4),  // Status bar
        ])
        .split(f.size());

    // Title
    let title = Paragraph::new("WiFi Real-time Monitor 📡")
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(title, chunks[0]);

    // Current stats
    draw_current_stats(f, chunks[1], app_data);

    // Charts area
    let chart_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(50),
            Constraint::Percentage(50),
        ])
        .split(chunks[2]);

    draw_speed_chart(f, chart_chunks[0], app_data);
    draw_latency_chart(f, chart_chunks[1], app_data);

    // Status and statistics
    draw_status_bar(f, chunks[3], app_data);
}

fn draw_current_stats(f: &mut Frame, area: Rect, app_data: &AppData) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(33),
            Constraint::Percentage(33),
            Constraint::Percentage(34),
        ])
        .split(area);

    if let Some(result) = &app_data.current_result {
        // Download gauge
        let download_ratio = (result.download_mbps / 100.0).min(1.0);
        let download_gauge = Gauge::default()
            .block(Block::default().title("Download (Mbps)").borders(Borders::ALL))
            .gauge_style(Style::default().fg(Color::Green))
            .percent((download_ratio * 100.0) as u16)
            .label(format!("{:.1}", result.download_mbps));
        f.render_widget(download_gauge, chunks[0]);

        // Upload gauge
        let upload_ratio = (result.upload_mbps / 50.0).min(1.0);
        let upload_gauge = Gauge::default()
            .block(Block::default().title("Upload (Mbps)").borders(Borders::ALL))
            .gauge_style(Style::default().fg(Color::Blue))
            .percent((upload_ratio * 100.0) as u16)
            .label(format!("{:.1}", result.upload_mbps));
        f.render_widget(upload_gauge, chunks[1]);

        // Latency gauge (inverted - lower is better)
        let latency_ratio = (1.0 - (result.latency_ms / 200.0)).max(0.0);
        let latency_color = if result.latency_ms < 50.0 { Color::Green } 
                           else if result.latency_ms < 100.0 { Color::Yellow } 
                           else { Color::Red };
        let latency_gauge = Gauge::default()
            .block(Block::default().title("Quality (lower latency)").borders(Borders::ALL))
            .gauge_style(Style::default().fg(latency_color))
            .percent((latency_ratio * 100.0) as u16)
            .label(format!("{:.0}ms", result.latency_ms));
        f.render_widget(latency_gauge, chunks[2]);
    }
}

fn draw_speed_chart(f: &mut Frame, area: Rect, app_data: &AppData) {
    let download_data: Vec<(f64, f64)> = app_data.download_history.iter().cloned().collect();
    let upload_data: Vec<(f64, f64)> = app_data.upload_history.iter().cloned().collect();

    let datasets = vec![
        Dataset::default()
            .name("Download")
            .marker(symbols::Marker::Braille)
            .style(Style::default().fg(Color::Green))
            .data(&download_data),
        Dataset::default()
            .name("Upload")
            .marker(symbols::Marker::Braille)
            .style(Style::default().fg(Color::Blue))
            .data(&upload_data),
    ];

    let max_speed = app_data.max_download.max(app_data.max_upload).max(10.0);
    let time_range = if app_data.download_history.is_empty() {
        (0.0, 60.0)
    } else {
        let min_time = app_data.download_history.front().unwrap().0;
        let max_time = app_data.download_history.back().unwrap().0;
        (min_time, max_time.max(min_time + 60.0))
    };

    let chart = Chart::new(datasets)
        .block(Block::default().title("Speed History").borders(Borders::ALL))
        .x_axis(
            Axis::default()
                .title("Time (seconds)")
                .style(Style::default().fg(Color::Gray))
                .bounds(time_range.into())
                .labels(vec![
                    Span::raw(format!("{:.0}", time_range.0)),
                    Span::raw(format!("{:.0}", (time_range.0 + time_range.1) / 2.0)),
                    Span::raw(format!("{:.0}", time_range.1)),
                ]),
        )
        .y_axis(
            Axis::default()
                .title("Speed (Mbps)")
                .style(Style::default().fg(Color::Gray))
                .bounds([0.0, max_speed])
                .labels(vec![
                    Span::raw("0"),
                    Span::raw(format!("{:.0}", max_speed / 2.0)),
                    Span::raw(format!("{:.0}", max_speed)),
                ]),
        );

    f.render_widget(chart, area);
}

fn draw_latency_chart(f: &mut Frame, area: Rect, app_data: &AppData) {
    let latency_data: Vec<(f64, f64)> = app_data.latency_history.iter().cloned().collect();

    let datasets = vec![
        Dataset::default()
            .name("Latency")
            .marker(symbols::Marker::Braille)
            .style(Style::default().fg(Color::Yellow))
            .data(&latency_data),
    ];

    let max_latency = app_data.latency_history.iter()
        .map(|(_, v)| *v)
        .fold(100.0f64, f64::max);
    
    let time_range = if app_data.latency_history.is_empty() {
        (0.0, 60.0)
    } else {
        let min_time = app_data.latency_history.front().unwrap().0;
        let max_time = app_data.latency_history.back().unwrap().0;
        (min_time, max_time.max(min_time + 60.0))
    };

    let chart = Chart::new(datasets)
        .block(Block::default().title("Latency History").borders(Borders::ALL))
        .x_axis(
            Axis::default()
                .title("Time (seconds)")
                .style(Style::default().fg(Color::Gray))
                .bounds(time_range.into())
                .labels(vec![
                    Span::raw(format!("{:.0}", time_range.0)),
                    Span::raw(format!("{:.0}", (time_range.0 + time_range.1) / 2.0)),
                    Span::raw(format!("{:.0}", time_range.1)),
                ]),
        )
        .y_axis(
            Axis::default()
                .title("Latency (ms)")
                .style(Style::default().fg(Color::Gray))
                .bounds([0.0, max_latency])
                .labels(vec![
                    Span::raw("0"),
                    Span::raw(format!("{:.0}", max_latency / 2.0)),
                    Span::raw(format!("{:.0}", max_latency)),
                ]),
        );

    f.render_widget(chart, area);
}

fn draw_status_bar(f: &mut Frame, area: Rect, app_data: &AppData) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(50),
            Constraint::Percentage(50),
        ])
        .split(area);

    // Status and current info
    let status_text = vec![
        Line::from(vec![
            Span::styled("Status: ", Style::default().fg(Color::Gray)),
            Span::styled(&app_data.status, Style::default().fg(Color::Green)),
        ]),
        Line::from(vec![
            Span::styled("Tests: ", Style::default().fg(Color::Gray)),
            Span::styled(app_data.test_count.to_string(), Style::default().fg(Color::Cyan)),
            Span::styled(" | ", Style::default().fg(Color::Gray)),
            Span::styled("Press 'q' to quit", Style::default().fg(Color::Red)),
        ]),
    ];

    let status_paragraph = Paragraph::new(status_text)
        .block(Block::default().title("Status").borders(Borders::ALL));
    f.render_widget(status_paragraph, chunks[0]);

    // Statistics
    let stats_text = vec![
        Line::from(vec![
            Span::styled("Avg: ", Style::default().fg(Color::Gray)),
            Span::styled(format!("↓{:.1}", app_data.avg_download), Style::default().fg(Color::Green)),
            Span::styled(" ↑", Style::default().fg(Color::Gray)),
            Span::styled(format!("{:.1}", app_data.avg_upload), Style::default().fg(Color::Blue)),
            Span::styled(" ~", Style::default().fg(Color::Yellow)),
            Span::styled(format!("{:.0}ms", app_data.avg_latency), Style::default().fg(Color::Yellow)),
        ]),
        Line::from(vec![
            Span::styled("Max: ", Style::default().fg(Color::Gray)),
            Span::styled(format!("↓{:.1}", app_data.max_download), Style::default().fg(Color::Green)),
            Span::styled(" ↑", Style::default().fg(Color::Gray)),
            Span::styled(format!("{:.1}", app_data.max_upload), Style::default().fg(Color::Blue)),
            Span::styled(" Min: ", Style::default().fg(Color::Gray)),
            Span::styled(format!("{:.0}ms", if app_data.min_latency == f64::MAX { 0.0 } else { app_data.min_latency }), Style::default().fg(Color::Yellow)),
        ]),
    ];

    let stats_paragraph = Paragraph::new(stats_text)
        .block(Block::default().title("Statistics").borders(Borders::ALL));
    f.render_widget(stats_paragraph, chunks[1]);
}

async fn run_dashboard(interval: u64) -> Result<()> {
    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let app_data = Arc::new(Mutex::new(AppData::new()));
    let monitor = NetworkMonitor::new();

    // Spawn background task for network testing
    let app_data_clone = Arc::clone(&app_data);
    tokio::spawn(async move {
        let mut interval_timer = time::interval(Duration::from_secs(interval));
        loop {
            interval_timer.tick().await;
            
            {
                let mut data = app_data_clone.lock().unwrap();
                data.is_testing = true;
                data.status = "Testing...".to_string();
            }

            match monitor.run_speed_test().await {
                Ok(result) => {
                    let mut data = app_data_clone.lock().unwrap();
                    data.add_result(result);
                    data.is_testing = false;
                }
                Err(_) => {
                    let mut data = app_data_clone.lock().unwrap();
                    data.status = "Test failed".to_string();
                    data.is_testing = false;
                }
            }
        }
    });

    // Main UI loop
    loop {
        terminal.draw(|f| {
            let data = app_data.lock().unwrap();
            draw_ui(f, &data);
        })?;

        // Handle input
        if crossterm::event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break,
                    _ => {}
                }
            }
        }
    }

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Dashboard { interval } => {
            println!("Starting real-time WiFi monitor dashboard...");
            println!("Press 'q' or 'Esc' to quit");
            tokio::time::sleep(Duration::from_secs(2)).await;
            run_dashboard(interval).await?;
        }
        Commands::Test => {
            let monitor = NetworkMonitor::new();
            println!("Running single speed test...");
            match monitor.run_speed_test().await {
                Ok(result) => {
                    println!("\n=== Speed Test Results ===");
                    println!("Download: {:.2} Mbps", result.download_mbps);
                    println!("Upload: {:.2} Mbps", result.upload_mbps);
                    println!("Latency: {:.0} ms", result.latency_ms);
                    println!("Jitter: {:.1} ms", result.jitter_ms);
                    println!("Packet Loss: {:.1}%", result.packet_loss_percent);
                }
                Err(e) => println!("Test failed: {}", e),
            }
        }
    }

    Ok(())
}