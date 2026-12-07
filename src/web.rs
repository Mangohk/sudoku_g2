//! Loopback web UI for the puzzle bank.
//!
//! The page starts and stops the existing generator and reads puzzles that
//! intake already stored. It does not solve a puzzle and it does not invent
//! steps when the `steps` table is empty. Uniqueness stays in the dancing-links
//! search used by intake.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rand::rngs::StdRng;
use rand::SeedableRng;
use serde::Serialize;
use tokio::net::TcpListener;

use crate::bank::{Bank, FieldFilter, IdHit, IdLookup, PuzzlePage, PuzzleQuery, PuzzleRecord};
use crate::generate::{generate_one_cancellable, random_seed, store_puzzle, GenerateOptions};
use crate::rescan::{
    dismiss_rescan_error, request_pause, rescan_status, resume_rescan, start_rescan, RescanControl,
    RescanRequest, RescanTarget,
};
use crate::trace::Step;
use crate::{Error, InsertResult};

/// Port used when `serve` is started without `--port`.
pub const DEFAULT_PORT: u16 = 8876;

/// Attempts one Start performs before it stops, when the request omits a limit.
///
/// A request that sends `0` does not use this default. Zero keeps generating
/// until Stop.
pub const DEFAULT_RUN_LIMIT: u32 = 10;

const LIMIT_ERROR: &str = "limit must be a whole number from 0 up. Use 0 to keep going until Stop.";

/// Hong Kong is UTC+8 all year, so a calendar day there starts at 16:00 the previous UTC day.
const HK_OFFSET_HOURS: i64 = 8;

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLE_CSS: &str = include_str!("../web/style.css");
const APP_JS: &str = include_str!("../web/app.js");
const FAVICON_SVG: &str = concat!(
    "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 32 32\">",
    "<rect width=\"32\" height=\"32\" rx=\"4\" fill=\"#14312e\"/>",
    "<path d=\"M6 6h20v20H6z\" fill=\"none\" stroke=\"#f6f1e6\" stroke-width=\"2\"/>",
    "<path d=\"M12.5 6v20M19.5 6v20M6 12.5h20M6 19.5h20\" stroke=\"#f6f1e6\" stroke-width=\"1.4\"/>",
    "</svg>"
);

/// Clue target shown in the Start form before a run begins.
#[derive(Debug, Clone, Copy)]
pub struct ServeDefaults {
    pub clues: u8,
    pub minimal: bool,
}

/// The local server and the generate loop it controls.
///
/// Dropping the last clone stops the loop and waits for the current attempt to
/// notice. That attempt is not written.
#[derive(Clone)]
pub struct Server {
    inner: Arc<ServerInner>,
}

struct ServerInner {
    database: PathBuf,
    defaults: ServeDefaults,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    tx: Sender<Command>,
    worker: Mutex<Option<JoinHandle<()>>>,
    rescan_worker: Mutex<Option<JoinHandle<()>>>,
}

struct Shared {
    status: Mutex<LiveStatus>,
}

#[derive(Debug, Clone)]
struct LiveStatus {
    state: RunState,
    activity: Activity,
    attempts: u64,
    stored: u64,
    skipped: u64,
    errors: u64,
    last_error: Option<String>,
    seed: Option<String>,
    clues: u8,
    minimal: bool,
    database: String,
    /// `0` keeps generating until Stop. Any other value is an attempt count.
    run_limit: u64,
    stopped_by: StopCause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RunState {
    Stopped,
    Running,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Activity {
    Idle,
    Generating,
    Storing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum StopCause {
    None,
    Requested,
    Limit,
}

#[derive(Serialize)]
struct StatusResponse {
    state: RunState,
    activity: Activity,
    attempts: u64,
    stored: u64,
    skipped: u64,
    errors: u64,
    last_error: Option<String>,
    /// Decimal string so a nanosecond seed is not rounded in the browser.
    seed: Option<String>,
    clues: u8,
    minimal: bool,
    database: String,
    /// `0` means this run continues until Stop.
    run_limit: u64,
    stopped_by: StopCause,
    bank_count: Option<i64>,
}

impl StatusResponse {
    fn from_live(live: LiveStatus, bank_count: Option<i64>) -> Self {
        Self {
            state: live.state,
            activity: live.activity,
            attempts: live.attempts,
            stored: live.stored,
            skipped: live.skipped,
            errors: live.errors,
            last_error: live.last_error,
            seed: live.seed,
            clues: live.clues,
            minimal: live.minimal,
            database: live.database,
            run_limit: live.run_limit,
            stopped_by: live.stopped_by,
            bank_count,
        }
    }
}

enum Command {
    Start(Job),
    Stop,
    Shutdown,
}

struct Job {
    target_clues: Option<u8>,
    seed: u64,
    /// `0` keeps generating until Stop. A positive value stops after that many
    /// attempts (stored, skipped, or failed).
    limit: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobEnd {
    Finished,
    Exit,
}

enum PollCmd {
    Continue,
    Stop,
    Exit,
}

enum Outcome {
    Stored,
    Skipped,
    Failed(String),
}

enum StartError {
    Busy,
    Failed(String),
}

struct StartRequest {
    clues: Option<u8>,
    minimal: Option<bool>,
    seed: Option<u64>,
    limit: Option<u64>,
}

#[derive(Debug, serde::Deserialize, Default)]
struct ListParams {
    clue_min: Option<u8>,
    clue_max: Option<u8>,
    created_after: Option<String>,
    created_before: Option<String>,
    skills_used: Option<String>,
    solvability: Option<String>,
    hardest_technique: Option<String>,
    classification: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Serialize)]
struct ListItem {
    puzzle_id: String,
    givens: String,
    clue_count: u8,
    created_at: String,
    skills_used: Option<String>,
    solvability: Option<String>,
    hardest_technique: Option<String>,
    step_count: u64,
}

#[derive(Serialize)]
struct ListResponse {
    puzzles: Vec<ListItem>,
    total: i64,
    limit: u32,
    offset: u32,
    /// Kept for older pages. Hardest technique is stored, so this is false.
    technique_unavailable: bool,
}

#[derive(Serialize)]
struct DetailResponse {
    puzzle_id: String,
    givens: String,
    solution: String,
    canonical_key: String,
    clue_count: u8,
    created_at: String,
    trace_catalog_rev: Option<String>,
    skills_used: Option<String>,
    solvability: Option<String>,
    hardest_technique: Option<String>,
    steps: Vec<Step>,
}

impl Server {
    pub fn new(database: impl AsRef<Path>, defaults: ServeDefaults) -> Result<Self, Error> {
        if defaults.clues > 81 {
            return Err(Error::InvalidQuery("clues must be from 0 to 81".into()));
        }
        let database = database.as_ref().to_path_buf();
        // Create the schema before the worker and status readers open the file
        // together. A fresh database used to fail that race on a very short
        // run, which left the run stopped with `stopped_by` still "none".
        let _prepared = Bank::open(&database)?;
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            status: Mutex::new(LiveStatus {
                state: RunState::Stopped,
                activity: Activity::Idle,
                attempts: 0,
                stored: 0,
                skipped: 0,
                errors: 0,
                last_error: None,
                seed: None,
                clues: defaults.clues,
                minimal: defaults.minimal,
                database: database.display().to_string(),
                run_limit: u64::from(DEFAULT_RUN_LIMIT),
                stopped_by: StopCause::None,
            }),
        });
        let worker_db = database.clone();
        let worker_shared = Arc::clone(&shared);
        let worker_stop = Arc::clone(&stop);
        let worker = std::thread::Builder::new()
            .name("sudoku-generate".into())
            .spawn(move || worker_loop(rx, worker_shared, worker_stop, worker_db))
            .expect("spawn generation thread");
        Ok(Self {
            inner: Arc::new(ServerInner {
                database,
                defaults,
                shared,
                stop,
                tx,
                worker: Mutex::new(Some(worker)),
                rescan_worker: Mutex::new(None),
            }),
        })
    }

    /// Router for the UI and the JSON API. Bind it with [`Self::listen`].
    pub fn router(&self) -> Router {
        Router::new()
            .route("/", get(index))
            .route("/index.html", get(index))
            .route("/style.css", get(css))
            .route("/app.js", get(javascript))
            .route("/favicon.svg", get(favicon))
            .route("/api/status", get(get_status))
            .route("/api/generate/start", post(post_start))
            .route("/api/generate/stop", post(post_stop))
            .route("/api/rescan/start", post(post_rescan_start))
            .route("/api/rescan/pause", post(post_rescan_pause))
            .route("/api/rescan/resume", post(post_rescan_resume))
            .route("/api/rescan/dismiss", post(post_rescan_dismiss))
            .route("/api/rescan/status", get(get_rescan_status))
            .route("/api/puzzles", get(get_puzzles))
            .route("/api/puzzles/:id", get(get_puzzle))
            .route("/api/stats", get(get_stats))
            .with_state(self.clone())
    }

    /// Serve the UI on `127.0.0.1:port` until Ctrl-C.
    ///
    /// A port of `0` asks the OS for a free port. The printed `open http://`
    /// line uses the bound address.
    pub async fn listen(self, port: u16) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let _bank = Bank::open(&self.inner.database)?;
        let addr = SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|err| format!("could not listen on 127.0.0.1:{port}: {err}"))?;
        let actual = listener.local_addr()?;
        println!("Sudoku Generator 2");
        println!("open http://{actual}");
        println!("database {}", self.inner.database.display());
        println!("listening on 127.0.0.1 only; press Ctrl-C to stop");
        let stop = Arc::clone(&self.inner.stop);
        let tx = self.inner.tx.clone();
        axum::serve(listener, self.router())
            .with_graceful_shutdown(async move {
                let _ = tokio::signal::ctrl_c().await;
                stop.store(true, Ordering::SeqCst);
                let _ = tx.send(Command::Stop);
                eprintln!("shutting down");
            })
            .await?;
        Ok(())
    }

    fn current_status(&self) -> StatusResponse {
        let live = lock(&self.inner.shared.status).clone();
        StatusResponse::from_live(live, self.read_bank_count())
    }

    fn read_bank_count(&self) -> Option<i64> {
        Bank::open(&self.inner.database)
            .ok()
            .and_then(|bank| bank.puzzle_count().ok())
    }

    fn start(&self, request: StartRequest) -> Result<StatusResponse, StartError> {
        let clues = request.clues.unwrap_or(self.inner.defaults.clues);
        if clues > 81 {
            return Err(StartError::Failed("clues must be from 0 to 81".into()));
        }
        let minimal = request.minimal.unwrap_or(self.inner.defaults.minimal);
        let seed = request.seed.unwrap_or_else(random_seed);
        let limit = request.limit.unwrap_or(u64::from(DEFAULT_RUN_LIMIT));
        let job = Job {
            target_clues: if minimal { None } else { Some(clues) },
            seed,
            limit,
        };
        // The status lock also covers the cancel flag and the command send, so
        // a stop cannot clear a start that has not been published yet.
        let mut status = lock(&self.inner.shared.status);
        if status.state != RunState::Stopped {
            return Err(StartError::Busy);
        }
        self.inner.stop.store(false, Ordering::SeqCst);
        status.state = RunState::Running;
        status.activity = Activity::Generating;
        status.attempts = 0;
        status.stored = 0;
        status.skipped = 0;
        status.errors = 0;
        status.last_error = None;
        status.seed = Some(seed.to_string());
        status.clues = clues;
        status.minimal = minimal;
        status.run_limit = limit;
        status.stopped_by = StopCause::None;
        if self.inner.tx.send(Command::Start(job)).is_err() {
            status.state = RunState::Stopped;
            status.activity = Activity::Idle;
            return Err(StartError::Failed("generation thread has stopped".into()));
        }
        let live = status.clone();
        drop(status);
        Ok(StatusResponse::from_live(live, self.read_bank_count()))
    }

    fn stop(&self) -> StatusResponse {
        let mut status = lock(&self.inner.shared.status);
        self.inner.stop.store(true, Ordering::SeqCst);
        if status.state == RunState::Running {
            status.state = RunState::Stopping;
        }
        let _ = self.inner.tx.send(Command::Stop);
        let live = status.clone();
        drop(status);
        StatusResponse::from_live(live, self.read_bank_count())
    }

    fn spawn_rescan(&self, all: bool, start: bool) -> Result<Option<crate::RescanStatus>, String> {
        let mut slot = lock(&self.inner.rescan_worker);
        if let Some(handle) = slot.take() {
            if !handle.is_finished() {
                *slot = Some(handle);
                return Err("a rescan is already running".into());
            }
        }
        if !start {
            let status = rescan_status(&self.inner.database).map_err(|err| err.to_string())?;
            if status.as_ref().map(|item| item.status.as_str()) != Some("paused") {
                return Err("there is no paused rescan to resume".into());
            }
        }
        let database = self.inner.database.clone();
        let handle = std::thread::Builder::new()
            .name("sudoku-rescan".into())
            .spawn(move || {
                let control = RescanControl::new();
                let result = if start {
                    let request = RescanRequest {
                        target: if all {
                            RescanTarget::All
                        } else {
                            RescanTarget::Missing
                        },
                        force: false,
                        enabled: crate::EnabledSet::all(),
                    };
                    start_rescan(&database, &request, &control, false, |_| {})
                } else {
                    resume_rescan(&database, &control, |_| {})
                };
                if let Err(err) = result {
                    eprintln!("rescan: {err}");
                }
            })
            .map_err(|err| err.to_string())?;
        *slot = Some(handle);
        rescan_status(&self.inner.database).map_err(|err| err.to_string())
    }
}

impl Drop for ServerInner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.tx.send(Command::Shutdown);
        if let Some(handle) = lock(&self.worker).take() {
            let _ = handle.join();
        }
        let _ = request_pause(&self.database);
        if let Some(handle) = lock(&self.rescan_worker).take() {
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    rx: Receiver<Command>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    database: PathBuf,
) {
    loop {
        match rx.recv() {
            Ok(Command::Start(job)) => {
                if run_job(&rx, &shared, &stop, &database, job) == JobEnd::Exit {
                    break;
                }
            }
            Ok(Command::Stop) => finish_job(&shared, &stop),
            Ok(Command::Shutdown) | Err(_) => break,
        }
    }
}

fn run_job(
    rx: &Receiver<Command>,
    shared: &Shared,
    stop: &AtomicBool,
    database: &Path,
    job: Job,
) -> JobEnd {
    if matches!(poll(rx, stop), PollCmd::Exit) {
        finish_job(shared, stop);
        return JobEnd::Exit;
    }
    if stop.load(Ordering::SeqCst) {
        finish_job(shared, stop);
        return JobEnd::Finished;
    }
    let mut bank = match open_bank(database) {
        Ok(bank) => bank,
        Err(err) => {
            fail_job(shared, err.to_string());
            finish_job(shared, stop);
            return JobEnd::Finished;
        }
    };
    let mut rng = StdRng::seed_from_u64(job.seed);
    let options = GenerateOptions {
        target_clues: job.target_clues,
    };
    loop {
        match poll(rx, stop) {
            PollCmd::Exit => {
                finish_job(shared, stop);
                return JobEnd::Exit;
            }
            PollCmd::Stop => break,
            PollCmd::Continue => {}
        }
        if run_limit_reached(shared, job.limit) {
            break;
        }
        set_activity(shared, Activity::Generating);
        let generated = generate_one_cancellable(&mut rng, &options, stop);
        match poll(rx, stop) {
            PollCmd::Exit => {
                finish_job(shared, stop);
                return JobEnd::Exit;
            }
            PollCmd::Stop => break,
            PollCmd::Continue => {}
        }
        match generated {
            Ok(None) => break,
            Ok(Some(puzzle)) => {
                set_activity(shared, Activity::Storing);
                match store_puzzle(&mut bank, &puzzle) {
                    Ok(InsertResult::Stored { .. }) => record_attempt(shared, Outcome::Stored),
                    Ok(InsertResult::Duplicate { .. }) => record_attempt(shared, Outcome::Skipped),
                    Err(err @ (Error::Database(_) | Error::Io(_))) => {
                        record_attempt(shared, Outcome::Failed(err.to_string()));
                        break;
                    }
                    Err(err) => record_attempt(shared, Outcome::Failed(err.to_string())),
                }
            }
            Err(err @ (Error::Database(_) | Error::Io(_))) => {
                record_attempt(shared, Outcome::Failed(err.to_string()));
                break;
            }
            Err(err) => {
                record_attempt(shared, Outcome::Failed(err.to_string()));
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    finish_job(shared, stop);
    JobEnd::Finished
}

/// Open the bank, retrying a lock that two connections can hit while the
/// schema is still being created.
fn open_bank(database: &Path) -> Result<Bank, Error> {
    let mut last = None;
    for attempt in 0..5 {
        match Bank::open(database) {
            Ok(bank) => return Ok(bank),
            Err(err) => {
                last = Some(err);
                if attempt + 1 < 5 {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
    Err(last.expect("open was tried"))
}

fn poll(rx: &Receiver<Command>, stop: &AtomicBool) -> PollCmd {
    loop {
        match rx.try_recv() {
            Ok(Command::Shutdown) | Err(TryRecvError::Disconnected) => return PollCmd::Exit,
            Ok(Command::Stop) => stop.store(true, Ordering::SeqCst),
            Ok(Command::Start(_)) => {}
            Err(TryRecvError::Empty) => {
                return if stop.load(Ordering::SeqCst) {
                    PollCmd::Stop
                } else {
                    PollCmd::Continue
                };
            }
        }
    }
}

fn finish_job(shared: &Shared, stop: &AtomicBool) {
    let mut status = lock(&shared.status);
    // A later Stop must not wipe a cause already published for this run.
    // `none` is only the value Start writes, so a stopped run that still
    // says `none` has not published its cause yet.
    if status.state == RunState::Stopped && status.stopped_by != StopCause::None {
        return;
    }
    let user_stop = stop.load(Ordering::SeqCst);
    let hit_limit = status.run_limit != 0 && status.attempts >= status.run_limit;
    status.state = RunState::Stopped;
    status.activity = Activity::Idle;
    status.stopped_by = if user_stop {
        StopCause::Requested
    } else if hit_limit {
        StopCause::Limit
    } else {
        StopCause::Requested
    };
}

/// `0` is not a limit. A positive run limit stops after that many attempts.
fn run_limit_reached(shared: &Shared, limit: u64) -> bool {
    limit != 0 && lock(&shared.status).attempts >= limit
}

fn fail_job(shared: &Shared, message: String) {
    let mut status = lock(&shared.status);
    status.errors += 1;
    status.last_error = Some(message);
}

fn set_activity(shared: &Shared, activity: Activity) {
    lock(&shared.status).activity = activity;
}

fn record_attempt(shared: &Shared, outcome: Outcome) {
    let mut status = lock(&shared.status);
    status.attempts += 1;
    match outcome {
        Outcome::Stored => status.stored += 1,
        Outcome::Skipped => status.skipped += 1,
        Outcome::Failed(message) => {
            status.errors += 1;
            status.last_error = Some(message);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn index() -> Response {
    static_page("text/html; charset=utf-8", INDEX_HTML)
}

async fn css() -> Response {
    static_page("text/css; charset=utf-8", STYLE_CSS)
}

async fn javascript() -> Response {
    static_page("text/javascript; charset=utf-8", APP_JS)
}

async fn favicon() -> Response {
    static_page("image/svg+xml", FAVICON_SVG)
}

fn static_page(content_type: &'static str, body: &'static str) -> Response {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        .body(Body::from(body))
        .expect("static response")
}

async fn get_status(State(server): State<Server>) -> Response {
    Json(server.current_status()).into_response()
}

async fn post_start(State(server): State<Server>, body: axum::body::Bytes) -> Response {
    let request = match parse_start(&body) {
        Ok(request) => request,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, &message),
    };
    match server.start(request) {
        Ok(status) => Json(status).into_response(),
        Err(StartError::Busy) => json_error(StatusCode::CONFLICT, "generation is already running"),
        Err(StartError::Failed(message)) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &message),
    }
}

async fn post_stop(State(server): State<Server>) -> Response {
    Json(server.stop()).into_response()
}

async fn get_rescan_status(State(server): State<Server>) -> Response {
    match rescan_status(&server.inner.database) {
        Ok(status) => Json(status).into_response(),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

async fn post_rescan_start(State(server): State<Server>, body: axum::body::Bytes) -> Response {
    let all = parse_rescan_all(&body);
    match all {
        Ok(all) => match server.spawn_rescan(all, true) {
            Ok(status) => Json(status).into_response(),
            Err(message) => json_error(StatusCode::CONFLICT, &message),
        },
        Err(message) => json_error(StatusCode::BAD_REQUEST, &message),
    }
}

async fn post_rescan_pause(State(server): State<Server>) -> Response {
    match request_pause(&server.inner.database) {
        Ok(()) => get_rescan_status(State(server)).await,
        Err(err) => json_error(StatusCode::CONFLICT, &err.to_string()),
    }
}

async fn post_rescan_dismiss(State(server): State<Server>) -> Response {
    match dismiss_rescan_error(&server.inner.database) {
        Ok(status) => Json(status).into_response(),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

async fn post_rescan_resume(State(server): State<Server>) -> Response {
    match server.spawn_rescan(false, false) {
        Ok(status) => Json(status).into_response(),
        Err(message) => json_error(StatusCode::CONFLICT, &message),
    }
}

fn parse_rescan_all(bytes: &[u8]) -> Result<bool, String> {
    if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Ok(false);
    }
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "rescan body must be a JSON object".to_string())?;
    match value.get("all") {
        None | Some(serde_json::Value::Null) => Ok(false),
        Some(serde_json::Value::Bool(all)) => Ok(*all),
        Some(_) => Err("all must be true or false".into()),
    }
}

async fn get_stats(State(server): State<Server>) -> Response {
    match Bank::open(&server.inner.database).and_then(|bank| bank.technique_stats()) {
        Ok(stats) => Json(stats).into_response(),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

async fn get_puzzles(State(server): State<Server>, Query(params): Query<ListParams>) -> Response {
    let query = match puzzle_query(&params) {
        Ok(query) => query,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, &message),
    };
    let technique_unavailable = false;
    match Bank::open(&server.inner.database).and_then(|bank| bank.list_puzzles(&query)) {
        Ok(page) => Json(list_response(page, technique_unavailable)).into_response(),
        Err(Error::InvalidQuery(message)) => json_error(StatusCode::BAD_REQUEST, &message),
        Err(err) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string()),
    }
}

async fn get_puzzle(State(server): State<Server>, AxumPath(id): AxumPath<String>) -> Response {
    match lookup_puzzle(&server, &id) {
        Ok(PuzzleLookup::Found(detail)) => Json(detail).into_response(),
        Ok(PuzzleLookup::Missing(message)) => json_error(StatusCode::NOT_FOUND, &message),
        Ok(PuzzleLookup::Ambiguous { message, matches }) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": message, "matches": matches })),
        )
            .into_response(),
        Err(LookupError::Rejected(message)) => json_error(StatusCode::BAD_REQUEST, &message),
        Err(LookupError::Database(err)) => {
            json_error(StatusCode::INTERNAL_SERVER_ERROR, &err.to_string())
        }
    }
}

enum PuzzleLookup {
    Found(DetailResponse),
    Missing(String),
    Ambiguous {
        message: String,
        matches: Vec<IdHit>,
    },
}

enum LookupError {
    Rejected(String),
    Database(Error),
}

fn lookup_puzzle(server: &Server, raw: &str) -> Result<PuzzleLookup, LookupError> {
    let id = raw.trim();
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(LookupError::Rejected(
            "That is not a puzzle id. Use the short id on a puzzle card, or the full id.".into(),
        ));
    }
    if id.len() < 4 || id.len() > 64 {
        return Err(LookupError::Rejected(
            "Enter at least 4 characters of the puzzle id, or the full id.".into(),
        ));
    }
    let id = id.to_ascii_lowercase();
    let bank = Bank::open(&server.inner.database).map_err(LookupError::Database)?;
    match bank.lookup_id(&id).map_err(LookupError::Database)? {
        IdLookup::One(puzzle_id) => {
            let record = bank
                .get(&puzzle_id)
                .map_err(LookupError::Database)?
                .ok_or_else(|| {
                    LookupError::Database(Error::InvalidQuery("puzzle disappeared".into()))
                })?;
            let steps = bank.steps(&puzzle_id).map_err(LookupError::Database)?;
            Ok(PuzzleLookup::Found(detail_response(record, steps)))
        }
        IdLookup::None => Ok(PuzzleLookup::Missing(if id.len() == 64 {
            format!("No puzzle has id {id}.")
        } else {
            format!("No puzzle starts with {id}.")
        })),
        IdLookup::Many { total, hits } => Ok(PuzzleLookup::Ambiguous {
            message: format!("{total} puzzles start with {id}. Enter more of the id."),
            matches: hits,
        }),
    }
}

fn list_response(page: PuzzlePage, technique_unavailable: bool) -> ListResponse {
    ListResponse {
        puzzles: page
            .puzzles
            .into_iter()
            .map(|puzzle| ListItem {
                puzzle_id: puzzle.puzzle_id,
                givens: puzzle.givens,
                clue_count: puzzle.clue_count,
                created_at: puzzle.created_at,
                skills_used: puzzle.skills_used,
                solvability: puzzle.solvability,
                hardest_technique: puzzle.hardest_technique,
                step_count: puzzle.step_count,
            })
            .collect(),
        total: page.total,
        limit: page.limit,
        offset: page.offset,
        technique_unavailable,
    }
}

fn detail_response(record: PuzzleRecord, steps: Vec<Step>) -> DetailResponse {
    DetailResponse {
        puzzle_id: record.puzzle_id,
        givens: record.givens,
        solution: record.solution,
        canonical_key: record.canonical_key,
        clue_count: record.clue_count,
        created_at: record.created_at,
        trace_catalog_rev: record.trace_catalog_rev,
        skills_used: record.skills_used,
        solvability: record.solvability,
        hardest_technique: record.hardest_technique,
        steps,
    }
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn parse_start(bytes: &[u8]) -> Result<StartRequest, String> {
    if bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Ok(StartRequest {
            clues: None,
            minimal: None,
            seed: None,
            limit: None,
        });
    }
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "start body must be a JSON object".to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "start body must be a JSON object".to_string())?;
    let clues = match object.get("clues") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(json_u8(value, "clues", 81)?),
    };
    let minimal = match object.get("minimal") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Bool(value)) => Some(*value),
        Some(_) => return Err("minimal must be true or false".into()),
    };
    let seed = match object.get("seed") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(json_u64(value)?),
    };
    let limit = match object.get("limit") {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(parse_limit(value)?),
    };
    Ok(StartRequest {
        clues,
        minimal,
        seed,
        limit,
    })
}

fn parse_limit(value: &serde_json::Value) -> Result<u64, String> {
    match value {
        serde_json::Value::Number(number) => number.as_u64().ok_or_else(|| LIMIT_ERROR.to_string()),
        serde_json::Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(LIMIT_ERROR.to_string());
            }
            text.parse::<u64>().map_err(|_| LIMIT_ERROR.to_string())
        }
        _ => Err(LIMIT_ERROR.to_string()),
    }
}

fn json_u8(value: &serde_json::Value, name: &str, max: u8) -> Result<u8, String> {
    let number =
        json_u64(value).map_err(|_| format!("{name} must be an integer from 0 to {max}"))?;
    if number > u64::from(max) {
        return Err(format!("{name} must be an integer from 0 to {max}"));
    }
    Ok(number as u8)
}

fn json_u64(value: &serde_json::Value) -> Result<u64, String> {
    match value {
        serde_json::Value::Number(number) => number
            .as_u64()
            .ok_or_else(|| "seed must be an integer from 0 to 18446744073709551615".to_string()),
        serde_json::Value::String(text) => text
            .trim()
            .parse::<u64>()
            .map_err(|_| "seed must be an integer from 0 to 18446744073709551615".to_string()),
        _ => Err("seed must be an integer from 0 to 18446744073709551615".into()),
    }
}

fn puzzle_query(params: &ListParams) -> Result<PuzzleQuery, String> {
    let clue_min = params.clue_min.unwrap_or(0);
    let clue_max = params.clue_max.unwrap_or(81);
    if clue_min > clue_max || clue_max > 81 {
        return Err("clue_min and clue_max must satisfy 0 <= clue_min <= clue_max <= 81".into());
    }
    let created_after = optional_bound("created_after", params.created_after.as_deref(), false)?;
    let created_before = optional_bound("created_before", params.created_before.as_deref(), true)?;
    Ok(PuzzleQuery {
        clue_min,
        clue_max,
        created_after,
        created_before,
        skills_used: text_filter(params.skills_used.as_deref()),
        solvability: solvability_filter(params.solvability.as_deref())?,
        hardest_technique: text_filter(params.hardest_technique.as_deref()),
        classification: parse_classification(params.classification.as_deref())?,
        limit: params.limit.unwrap_or(0),
        offset: params.offset.unwrap_or(0),
    })
}

fn optional_bound(
    field: &str,
    value: Option<&str>,
    end_of_day: bool,
) -> Result<Option<String>, String> {
    match value.map(str::trim).filter(|text| !text.is_empty()) {
        None => Ok(None),
        Some(value) => Ok(Some(normalize_created_bound(field, value, end_of_day)?)),
    }
}

fn normalize_query_text(text: &str) -> String {
    text.trim()
        .chars()
        .map(|ch| match ch {
            ' ' | '-' => '_',
            other => other.to_ascii_lowercase(),
        })
        .collect()
}

fn normalize_created_bound(field: &str, value: &str, end_of_day: bool) -> Result<String, String> {
    let value = value.trim();
    if is_calendar_date(value) {
        // Inclusive Hong Kong calendar day. UTC midnight would drop puzzles
        // whose local date is already the next day.
        let year: i32 = value[0..4].parse().unwrap_or(1970);
        let month: u32 = value[5..7].parse().unwrap_or(1);
        let day: u32 = value[8..10].parse().unwrap_or(1);
        let end_hour = u32::try_from(23 - HK_OFFSET_HOURS).unwrap_or(15);
        let start_hour = u32::try_from(24 - HK_OFFSET_HOURS).unwrap_or(16);
        return if end_of_day {
            Ok(format!(
                "{year:04}-{month:02}-{day:02}T{end_hour:02}:59:59Z"
            ))
        } else {
            let (year, month, day) = previous_calendar_day(year, month, day);
            Ok(format!(
                "{year:04}-{month:02}-{day:02}T{start_hour:02}:00:00Z"
            ))
        };
    }
    let stamp = if value.ends_with('Z') || value.ends_with('z') {
        &value[..value.len() - 1]
    } else {
        value
    };
    if is_timestamp(stamp) {
        return Ok(format!("{stamp}Z"));
    }
    Err(format!(
        "{field} must be YYYY-MM-DD or YYYY-MM-DDTHH:MM:SSZ"
    ))
}

fn previous_calendar_day(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    if day > 1 {
        return (year, month, day - 1);
    }
    if month > 1 {
        let previous = month - 1;
        return (year, previous, days_in_month(year, previous));
    }
    (year - 1, 12, 31)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn is_calendar_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = value[0..4].parse::<u16>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<u8>() else {
        return false;
    };
    let Ok(day) = value[8..10].parse::<u8>() else {
        return false;
    };
    year >= 1970 && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn is_timestamp(value: &str) -> bool {
    if value.len() != 19 || !is_calendar_date(&value[..10]) || value.as_bytes()[10] != b'T' {
        return false;
    }
    let bytes = value.as_bytes();
    if bytes[13] != b':' || bytes[16] != b':' {
        return false;
    }
    let Ok(hour) = value[11..13].parse::<u8>() else {
        return false;
    };
    let Ok(minute) = value[14..16].parse::<u8>() else {
        return false;
    };
    let Ok(second) = value[17..19].parse::<u8>() else {
        return false;
    };
    hour <= 23 && minute <= 59 && second <= 59
}

fn parse_classification(value: Option<&str>) -> Result<Option<String>, String> {
    let Some(text) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    match crate::bank::canonical_classification(text) {
        Some(class) => Ok(Some(class.to_string())),
        None => Err(crate::bank::CLASSIFICATION_ERROR.into()),
    }
}

fn text_filter(value: Option<&str>) -> FieldFilter {
    match value.map(str::trim).filter(|text| !text.is_empty()) {
        None | Some("any") => FieldFilter::Any,
        Some("unset") => FieldFilter::Unset,
        Some(text) => FieldFilter::Contains(normalize_query_text(text)),
    }
}

fn solvability_filter(value: Option<&str>) -> Result<FieldFilter, String> {
    let Some(text) = value.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(FieldFilter::Any);
    };
    match text {
        "any" => Ok(FieldFilter::Any),
        "unset" => Ok(FieldFilter::Unset),
        "game" | "appendix" | "engine_only" => Ok(FieldFilter::Equals(text.to_string())),
        _ => Err("solvability must be any, unset, game, appendix, or engine_only".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_bounds_are_inclusive_hong_kong_days() {
        assert_eq!(
            normalize_created_bound("created_after", "2026-11-30", false).unwrap(),
            "2026-11-29T16:00:00Z"
        );
        assert_eq!(
            normalize_created_bound("created_before", "2026-11-30", true).unwrap(),
            "2026-11-30T15:59:59Z"
        );
        assert_eq!(
            normalize_created_bound("created_after", "2024-03-01", false).unwrap(),
            "2024-02-29T16:00:00Z"
        );
        assert_eq!(
            normalize_created_bound("created_after", "2026-03-01", false).unwrap(),
            "2026-02-28T16:00:00Z"
        );
        assert_eq!(
            normalize_created_bound("created_after", "2024-03-05T01:02:03Z", false).unwrap(),
            "2024-03-05T01:02:03Z"
        );
        assert!(normalize_created_bound("created_after", "March", false).is_err());
        assert!(normalize_created_bound("created_after", "2024-13-01", false).is_err());
    }

    #[test]
    fn start_body_accepts_a_string_seed_and_rejects_bad_clues() {
        let body = parse_start(br#"{"clues":40,"minimal":true,"seed":"12","limit":10}"#).unwrap();
        assert_eq!(body.clues, Some(40));
        assert_eq!(body.minimal, Some(true));
        assert_eq!(body.seed, Some(12));
        assert_eq!(body.limit, Some(10));
        assert!(parse_start(br#"{"clues":90}"#).is_err());
        assert_eq!(parse_start(br#"{"limit":0}"#).unwrap().limit, Some(0));
        assert_eq!(parse_start(br#"{"limit":1001}"#).unwrap().limit, Some(1001));
        assert_eq!(
            parse_start(br#"{"limit":"50000"}"#).unwrap().limit,
            Some(50_000)
        );
        let rejected = match parse_start(br#"{"limit":-1}"#) {
            Err(message) => message,
            Ok(_) => panic!("negative limit was accepted"),
        };
        assert!(!rejected.contains("1000"), "{rejected}");
        assert!(rejected.contains("0"), "{rejected}");
        assert!(parse_start(br#"{"limit":1.5}"#).is_err());
        assert!(parse_start(br#"{"limit":"nope"}"#).is_err());
        assert!(parse_start(b"[]").is_err());
        let empty = parse_start(b"").unwrap();
        assert!(empty.seed.is_none());
        assert!(empty.limit.is_none());
    }

    #[test]
    fn run_limit_copy_has_no_thousand_cap() {
        let js = include_str!("../web/app.js");
        let html = include_str!("../web/index.html");
        assert!(!js.contains("1 to 1000"));
        assert!(js.contains("Use 0 to keep going until Stop"));
        assert!(js.contains("This run continues until Stop"));
        assert!(!html.contains("max=\"1000\""));
        assert!(html.contains("min=\"0\""));
        assert!(html.contains("0 keeps going until Stop"));
    }

    #[test]
    fn statistics_tab_asks_the_bank_for_technique_counts() {
        let html = include_str!("../web/index.html");
        let js = include_str!("../web/app.js");
        assert!(html.contains("id=\"tab-stats\""));
        assert!(html.contains(">Statistics<"));
        assert!(html.contains("id=\"stats-pane\""));
        assert!(js.contains("/api/stats"));
        assert!(js.contains("unsolved_by_skills"));
        assert!(js.contains("Existing skills cannot finish"));
        assert!(js.contains("not_stored"));
        assert!(!js.contains("techniques.sort"));
        for tech in crate::catalog::GAME {
            assert!(
                js.contains(&format!("{}:", tech.id)),
                "missing label for {}",
                tech.id
            );
        }
    }

    #[test]
    fn statistics_lists_one_class_from_the_puzzle_api() {
        let html = include_str!("../web/index.html");
        let js = include_str!("../web/app.js");
        assert!(html.contains("id=\"stats-list\""));
        assert!(js.contains("params.set(\"classification\""));
        assert!(js.contains("CLASS_PAGE = 100"));
        assert!(js.contains("No puzzles in this class."));
        assert!(js.contains("unsolved_by_skills"));
        assert!(js.contains("not_stored"));
        assert!(!js.contains("classification=dlx_csp"));
    }

    #[test]
    fn replay_buttons_disable_when_they_would_not_move() {
        let js = include_str!("../web/app.js");
        assert!(js.contains("firstButton.disabled = cursor <= 0"));
        assert!(js.contains("previousButton.disabled = cursor <= 0"));
        assert!(js.contains("nextButton.disabled = cursor >= lastStep"));
        assert!(js.contains("lastButton.disabled = cursor >= lastStep"));
    }

    #[test]
    fn step_title_uses_ink_on_the_card() {
        let css = include_str!("../web/style.css");
        let js = include_str!("../web/app.js");
        assert!(js.contains("step-skill"));
        assert!(js.contains("Engine fallback"));
        assert!(js.contains("normalizePuzzleId"));
        assert!(js.contains("name=\"how-solved\"") || js.contains("how-solved"));
        assert!(js.contains("shownDeduction"));
        assert!(js.contains("noteFetchProblem"));
        assert!(js.contains("formatCatalog"));
        assert!(!js.contains("eyebrow"));
        let rule = css.split(".step-skill").nth(1).expect("step title rule");
        assert!(rule.contains("#1c211e"));
    }
}
