use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use rand::rngs::StdRng;
use rand::SeedableRng;
use rusqlite::params;
use serde_json::{json, Value};
use sudoku_generator::web::{ServeDefaults, Server};
use sudoku_generator::{
    generate_one, Bank, GenerateOptions, InsertResult, PatternCell, Placement, Puzzle, Reason, Step,
};
use tower::ServiceExt;

fn temp_db(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "sudoku-web-{name}-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn cleanup(path: &Path) {
    let text = path.to_string_lossy().to_string();
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{text}-wal"));
    let _ = std::fs::remove_file(format!("{text}-shm"));
}

fn server(path: &Path) -> Server {
    Server::new(
        path,
        ServeDefaults {
            clues: 36,
            minimal: false,
        },
    )
    .unwrap()
}

async fn call_text(
    server: &Server,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.unwrap_or("").to_string()))
        .unwrap();
    let response = server.router().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn call_json(
    server: &Server,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, Value) {
    let (status, text) = call_text(server, method, uri, body).await;
    let json = if text.trim_start().starts_with('{') || text.trim_start().starts_with('[') {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    } else {
        Value::String(text)
    };
    (status, json)
}

fn stored_id(result: InsertResult) -> String {
    match result {
        InsertResult::Stored { puzzle_id, .. } => puzzle_id,
        InsertResult::Duplicate { puzzle_id, .. } => panic!("duplicate {puzzle_id}"),
    }
}

fn sample_step() -> Step {
    let mut candidates = vec![0u16; 81];
    candidates[0] = 1 << 4;
    Step {
        index: 0,
        skill_id: "naked_single".into(),
        template_id: "naked_single.standard".into(),
        facts: json!({"cell": "R1C1", "digit": 5}),
        pattern: vec![PatternCell {
            r: 0,
            c: 0,
            role: "placement".into(),
            notes: vec![5],
        }],
        placements: vec![Placement { r: 0, c: 0, d: 5 }],
        eliminations: vec![Placement { r: 0, c: 1, d: 5 }],
        reason: Reason {
            short: "R1C1 can only be 5.".into(),
            detailed: "Every other digit is already used in the row, column, or box.".into(),
            observation: "R1C1 has only 5 left in its notes.".into(),
            deduction: "A cell with one candidate must be that digit.".into(),
            action: "Place 5 in R1C1.".into(),
        },
        candidates_after: candidates,
    }
}

#[tokio::test]
async fn list_filters_and_detail_show_stored_steps_only() {
    let path = temp_db("list");
    let mut bank = Bank::open(&path).unwrap();
    let mut older_rng = StdRng::seed_from_u64(1);
    let older_puzzle = generate_one(
        &mut older_rng,
        &GenerateOptions {
            target_clues: Some(81),
        },
    )
    .unwrap();
    let older = stored_id(bank.insert_puzzle(&older_puzzle).unwrap());

    let mut newer_rng = StdRng::seed_from_u64(2);
    let newer_full = generate_one(
        &mut newer_rng,
        &GenerateOptions {
            target_clues: Some(81),
        },
    )
    .unwrap();
    let mut givens = newer_full.givens;
    givens.clear_index(0);
    let newer_puzzle = Puzzle {
        givens,
        solution: newer_full.solution,
    };
    let newer = stored_id(bank.insert_puzzle(&newer_puzzle).unwrap());
    bank.insert_step(&newer, &sample_step()).unwrap();
    drop(bank);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE puzzles SET created_at = '2020-01-01T00:00:00Z' WHERE puzzle_id = ?1",
        params![&older],
    )
    .unwrap();
    conn.execute(
        "UPDATE puzzles SET created_at = '2024-06-01T00:00:00Z', skills_used = ?1, solvability = 'game' WHERE puzzle_id = ?2",
        params![r#"["naked_single","hidden_single"]"#, &newer],
    )
    .unwrap();
    drop(conn);

    let server = server(&path);
    let (status, page) = call_json(&server, "GET", "/api/puzzles", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["total"], 2);
    assert_eq!(page["puzzles"][0]["puzzle_id"], newer);
    assert_eq!(page["puzzles"][1]["puzzle_id"], older);
    assert!(page["puzzles"][0]["hardest_technique"].is_null());
    assert_eq!(page["puzzles"][0]["step_count"], 1);
    assert_eq!(page["puzzles"][1]["step_count"], 0);

    let (status, only_full) = call_json(&server, "GET", "/api/puzzles?clue_min=81", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(only_full["total"], 1);
    assert_eq!(only_full["puzzles"][0]["puzzle_id"], older);

    let (status, only_sparse) = call_json(&server, "GET", "/api/puzzles?clue_max=80", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(only_sparse["puzzles"][0]["puzzle_id"], newer);
    assert!(only_sparse["puzzles"][0]["givens"]
        .as_str()
        .unwrap()
        .contains('.'));

    let (status, recent) = call_json(
        &server,
        "GET",
        "/api/puzzles?created_after=2023-01-01",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recent["total"], 1);
    assert_eq!(recent["puzzles"][0]["puzzle_id"], newer);

    let (status, early) = call_json(
        &server,
        "GET",
        "/api/puzzles?created_before=2021-01-01",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(early["total"], 1);
    assert_eq!(early["puzzles"][0]["puzzle_id"], older);

    let (status, unset_skills) =
        call_json(&server, "GET", "/api/puzzles?skills_used=unset", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unset_skills["puzzles"][0]["puzzle_id"], older);

    let (status, skill) = call_json(
        &server,
        "GET",
        "/api/puzzles?skills_used=hidden_single",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(skill["total"], 1);
    assert_eq!(skill["puzzles"][0]["puzzle_id"], newer);

    let (status, game) = call_json(&server, "GET", "/api/puzzles?solvability=game", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(game["total"], 1);
    let (status, unset_solv) =
        call_json(&server, "GET", "/api/puzzles?solvability=unset", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unset_solv["puzzles"][0]["puzzle_id"], older);

    let (status, bad_solv) = call_json(&server, "GET", "/api/puzzles?solvability=nope", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(bad_solv["error"].as_str().unwrap().contains("solvability"));

    let (status, any_technique) =
        call_json(&server, "GET", "/api/puzzles?hardest_technique=unset", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(any_technique["total"], 2);
    let (status, one_technique) = call_json(
        &server,
        "GET",
        "/api/puzzles?hardest_technique=naked_single",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(one_technique["total"], 0);

    let (status, _backwards) =
        call_json(&server, "GET", "/api/puzzles?clue_min=50&clue_max=40", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, wide) = call_json(&server, "GET", "/api/puzzles?limit=500", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(wide["limit"], 100);

    let (status, empty_detail) =
        call_json(&server, "GET", &format!("/api/puzzles/{older}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty_detail["givens"], older_puzzle.givens.to_line());
    assert_eq!(empty_detail["solution"], older_puzzle.solution.to_line());
    assert_eq!(empty_detail["clue_count"], 81);
    assert!(empty_detail["solution"]
        .as_str()
        .unwrap()
        .chars()
        .all(|ch| ch != '.'));
    assert!(empty_detail["skills_used"].is_null());
    assert!(empty_detail["solvability"].is_null());
    assert!(empty_detail["hardest_technique"].is_null());
    assert_eq!(empty_detail["steps"], json!([]));

    let (status, traced) = call_json(&server, "GET", &format!("/api/puzzles/{newer}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(traced["givens"], newer_puzzle.givens.to_line());
    assert_eq!(traced["solution"], newer_puzzle.solution.to_line());
    assert_eq!(traced["steps"][0]["skill_id"], "naked_single");
    assert_eq!(traced["steps"][0]["reason"]["short"], "R1C1 can only be 5.");
    assert_eq!(
        traced["steps"][0]["reason"]["observation"],
        "R1C1 has only 5 left in its notes."
    );
    assert_eq!(traced["steps"][0]["reason"]["action"], "Place 5 in R1C1.");
    assert_eq!(traced["steps"][0]["pattern"][0]["role"], "placement");
    assert_eq!(traced["steps"][0]["placements"][0]["d"], 5);
    assert_eq!(traced["steps"][0]["eliminations"][0]["c"], 1);
    assert_eq!(
        traced["steps"][0]["candidates_after"]
            .as_array()
            .unwrap()
            .len(),
        81
    );

    let upper = newer.to_ascii_uppercase();
    let (status, _) = call_json(&server, "GET", &format!("/api/puzzles/{upper}"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, missing) = call_json(
        &server,
        "GET",
        "/api/puzzles/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(missing["error"]
        .as_str()
        .unwrap()
        .contains("No puzzle has id"));

    drop(server);
    cleanup(&path);
}

#[tokio::test]
async fn start_and_stop_use_intake_and_then_halt() {
    let path = temp_db("run");
    let mut seeded = StdRng::seed_from_u64(99);
    let first = generate_one(
        &mut seeded,
        &GenerateOptions {
            target_clues: Some(81),
        },
    )
    .unwrap();
    let mut bank = Bank::open(&path).unwrap();
    let original = stored_id(bank.insert_puzzle(&first).unwrap());
    drop(bank);

    let server = server(&path);
    let (status, running) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"clues":81,"minimal":false,"seed":99,"limit":1000}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(running["state"], "running");
    assert_eq!(running["seed"], "99");
    assert_eq!(running["clues"], 81);
    assert_eq!(running["minimal"], false);

    let (status, again) = call_json(&server, "POST", "/api/generate/start", Some("{}")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(again["error"], "generation is already running");

    let (status, bad) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"clues":99}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(bad["error"].as_str().unwrap().contains("clues"));

    let seen = wait_for(&server, |status| {
        status["skipped"].as_u64().unwrap_or(0) >= 1
    })
    .await;
    assert!(seen["attempts"].as_u64().unwrap() >= 1);

    let (status, stopping) = call_json(&server, "POST", "/api/generate/stop", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(stopping["state"] == "stopping" || stopping["state"] == "stopped");

    let stopped = wait_for(&server, |status| status["state"] == "stopped").await;
    assert_eq!(stopped["errors"], 0);
    let attempts = stopped["attempts"].as_u64().unwrap();
    let stored = stopped["stored"].as_u64().unwrap();
    let skipped = stopped["skipped"].as_u64().unwrap();
    assert_eq!(attempts, stored + skipped);
    assert!(skipped >= 1);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (_, later) = call_json(&server, "GET", "/api/status", None).await;
    assert_eq!(later["state"], "stopped");
    assert_eq!(later["attempts"], attempts);
    assert_eq!(later["stored"], stored);
    assert_eq!(later["bank_count"], stored + 1);

    let (status, page) = call_json(&server, "GET", "/api/puzzles?limit=100", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["total"], stored + 1);
    let (status, detail) =
        call_json(&server, "GET", &format!("/api/puzzles/{original}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["solution"].as_str().unwrap().len(), 81);
    assert!(!detail["solution"].as_str().unwrap().contains('.'));
    assert_eq!(detail["steps"], json!([]));

    let (status, restarted) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"clues":81,"seed":"7","limit":1000}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restarted["state"], "running");
    assert_eq!(restarted["seed"], "7");
    let _ = call_json(&server, "POST", "/api/generate/stop", None).await;
    wait_for(&server, |status| status["state"] == "stopped").await;

    let (status, shell) = call_text(&server, "GET", "/", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(shell.contains("id=\"start\""));
    assert!(shell.contains("id=\"stop\""));
    assert!(shell.contains("id=\"puzzle-list\""));
    assert!(shell.contains("id=\"detail\""));
    let (status, script) = call_text(&server, "GET", "/app.js", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(script.contains("No solving steps are stored for this puzzle."));
    assert!(script.contains("Stored solution"));
    assert!(script.contains("/api/generate/start"));
    assert!(script.contains("/api/generate/stop"));
    assert!(script.contains("/api/puzzles"));

    drop(server);
    cleanup(&path);
}

#[tokio::test]
async fn start_stops_after_the_run_limit() {
    let path = temp_db("cap");
    let server = server(&path);
    let (status, running) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"clues":81,"limit":2,"seed":5}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(running["state"], "running");
    assert_eq!(running["run_limit"], 2);

    // Wait for the cause itself. A very short run used to be observed as
    // stopped while `stopped_by` was still "none".
    let stopped = wait_for(&server, |status| {
        status["state"] == "stopped" && status["stopped_by"] == "limit"
    })
    .await;
    assert_eq!(stopped["attempts"], 2);
    assert_eq!(stopped["errors"], 0);
    assert_eq!(
        stopped["attempts"],
        stopped["stored"].as_u64().unwrap() + stopped["skipped"].as_u64().unwrap()
    );
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (_, later) = call_json(&server, "GET", "/api/status", None).await;
    assert_eq!(later["state"], "stopped");
    assert_eq!(later["stopped_by"], "limit");
    assert_eq!(later["attempts"], 2);
    assert_eq!(later["bank_count"], later["stored"]);

    let (status, missing_limit) =
        call_json(&server, "POST", "/api/generate/start", Some("{}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(missing_limit["state"], "running");
    assert_eq!(missing_limit["run_limit"], 10);
    let _ = call_json(&server, "POST", "/api/generate/stop", None).await;
    let default_stopped = wait_for(&server, |status| status["state"] == "stopped").await;
    assert_eq!(default_stopped["stopped_by"], "requested");

    let (status, unlimited) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"clues":81,"limit":0,"seed":11}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unlimited["state"], "running");
    assert_eq!(unlimited["run_limit"], 0);
    assert_eq!(unlimited["stopped_by"], "none");
    let still_going = wait_for(&server, |status| {
        status["state"] == "running" && status["attempts"].as_u64().unwrap_or(0) >= 2
    })
    .await;
    assert_eq!(still_going["stopped_by"], "none");
    assert_eq!(still_going["run_limit"], 0);
    let (status, stopping) = call_json(&server, "POST", "/api/generate/stop", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(stopping["state"] == "stopping" || stopping["state"] == "stopped");
    let unlimited_stopped = wait_for(&server, |status| status["state"] == "stopped").await;
    assert_eq!(unlimited_stopped["stopped_by"], "requested");
    assert!(unlimited_stopped["attempts"].as_u64().unwrap() >= 2);
    let unlimited_attempts = unlimited_stopped["attempts"].as_u64().unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (_, unlimited_later) = call_json(&server, "GET", "/api/status", None).await;
    assert_eq!(unlimited_later["state"], "stopped");
    assert_eq!(unlimited_later["stopped_by"], "requested");
    assert_eq!(unlimited_later["attempts"], unlimited_attempts);

    let (status, wide) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"clues":81,"limit":1001,"seed":3}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(wide["state"], "running");
    assert_eq!(wide["run_limit"], 1001);
    let _ = call_json(&server, "POST", "/api/generate/stop", None).await;
    let wide_stopped = wait_for(&server, |status| status["state"] == "stopped").await;
    assert_eq!(wide_stopped["stopped_by"], "requested");
    assert!(wide_stopped["attempts"].as_u64().unwrap() < 1001);

    let (status, negative) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"limit":-1}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let message = negative["error"].as_str().unwrap();
    assert!(!message.contains("1000"), "{message}");
    assert!(message.contains("0"), "{message}");
    let (status, fraction) = call_json(
        &server,
        "POST",
        "/api/generate/start",
        Some(r#"{"limit":1.5}"#),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!fraction["error"].as_str().unwrap().contains("1000"));

    drop(server);
    cleanup(&path);
}

#[tokio::test]
async fn hong_kong_dates_and_short_ids() {
    let path = temp_db("hk");
    let mut rng = StdRng::seed_from_u64(21);
    let puzzle = generate_one(
        &mut rng,
        &GenerateOptions {
            target_clues: Some(81),
        },
    )
    .unwrap();
    let mut bank = Bank::open(&path).unwrap();
    let original = stored_id(bank.insert_puzzle(&puzzle).unwrap());
    drop(bank);
    let evening = "2026-11-29T16:36:45Z";
    let first = format!("{:0<64}", "abc123");
    let second = format!("{:0<64}", "abc124");
    assert_eq!(first.len(), 64);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE puzzles SET puzzle_id = ?1, created_at = ?2 WHERE puzzle_id = ?3",
        params![first, evening, original],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO puzzles (
            puzzle_id, givens, solution, canonical_key, clue_count, created_at,
            trace_catalog_rev, skills_used, solvability
         )
         SELECT ?1, givens, solution, ?2, clue_count, created_at, NULL, NULL, NULL
         FROM puzzles WHERE puzzle_id = ?3",
        params![second, format!("key-{second}"), first],
    )
    .unwrap();
    drop(conn);

    let server = server(&path);
    let (status, on_the_day) = call_json(
        &server,
        "GET",
        "/api/puzzles?created_after=2026-11-30",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{on_the_day}");
    assert_eq!(on_the_day["total"], 2);

    let (status, same_day) = call_json(
        &server,
        "GET",
        "/api/puzzles?created_after=2026-11-30&created_before=2026-11-30",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(same_day["total"], 2);

    let (status, next_day) = call_json(
        &server,
        "GET",
        "/api/puzzles?created_after=2026-12-01",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next_day["total"], 0);

    let (status, day_before) = call_json(
        &server,
        "GET",
        "/api/puzzles?created_before=2026-11-29",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(day_before["total"], 0);

    let (status, one) = call_json(&server, "GET", "/api/puzzles/abc123", None).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["puzzle_id"], first);
    assert_eq!(one["solution"].as_str().unwrap().len(), 81);

    let (status, many) = call_json(&server, "GET", "/api/puzzles/abc12", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{many}");
    assert!(many["error"]
        .as_str()
        .unwrap()
        .contains("Enter more of the id"));
    assert_eq!(many["matches"].as_array().unwrap().len(), 2);

    let (status, none) = call_json(&server, "GET", "/api/puzzles/deadbeef", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(none["error"]
        .as_str()
        .unwrap()
        .contains("No puzzle starts with"));

    let (status, bad) = call_json(&server, "GET", "/api/puzzles/nope", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(bad["error"].as_str().unwrap().contains("not a puzzle id"));

    let (status, technique) = call_json(
        &server,
        "GET",
        "/api/puzzles?hardest_technique=naked_single",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(technique["total"], 0);
    assert_eq!(technique["technique_unavailable"], false);

    drop(server);
    cleanup(&path);
}

async fn wait_for(server: &Server, mut pred: impl FnMut(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        let (status, body) = call_json(server, "GET", "/api/status", None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if pred(&body) {
            return body;
        }
        if started.elapsed() > Duration::from_secs(20) {
            panic!("timed out waiting for status: {body}");
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[test]
fn cli_help_legacy_generate_and_serve_bind_loopback() {
    let bin = env!("CARGO_BIN_EXE_sudoku-generator");
    let help = Command::new(bin).arg("--help").output().unwrap();
    assert!(
        help.status.success(),
        "{}",
        String::from_utf8_lossy(&help.stderr)
    );
    let help_text = String::from_utf8(help.stdout).unwrap();
    assert!(help_text.contains("serve"), "{help_text}");
    assert!(help_text.contains("generate"), "{help_text}");
    assert!(help_text.contains("rescan"), "{help_text}");

    let rescan_help = Command::new(bin)
        .args(["rescan", "--help"])
        .output()
        .unwrap();
    assert!(rescan_help.status.success());
    let rescan_text = String::from_utf8(rescan_help.stdout).unwrap();
    for word in [
        "start",
        "pause",
        "resume",
        "status",
        "updated",
        "unfinished",
    ] {
        assert!(
            rescan_text.to_lowercase().contains(word),
            "rescan help missing {word}: {rescan_text}"
        );
    }
    assert!(
        rescan_text.contains("50,000") || rescan_text.contains("--all"),
        "{rescan_text}"
    );
    let start_help = Command::new(bin)
        .args(["rescan", "start", "--help"])
        .output()
        .unwrap();
    let start_text = String::from_utf8(start_help.stdout).unwrap();
    assert!(start_text.contains("--all"), "{start_text}");
    assert!(
        start_text.to_lowercase().contains("givens")
            || start_text.contains("solution")
            || rescan_text.contains("solution"),
        "{start_text}"
    );

    let serve_help = Command::new(bin)
        .args(["serve", "--help"])
        .output()
        .unwrap();
    assert!(serve_help.status.success());
    let serve_text = String::from_utf8(serve_help.stdout).unwrap();
    assert!(serve_text.contains("8876"), "{serve_text}");
    assert!(
        serve_text.contains("127.0.0.1") || serve_text.contains("puzzles.sqlite"),
        "{serve_text}"
    );

    let path = temp_db("cli");
    let generated = Command::new(bin)
        .args([
            "--count",
            "1",
            "--seed",
            "11",
            "--clues",
            "81",
            "--database",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        generated.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&generated.stdout),
        String::from_utf8_lossy(&generated.stderr)
    );
    let stdout = String::from_utf8(generated.stdout).unwrap();
    assert!(stdout.contains("stored"), "{stdout}");
    assert!(stdout.contains("done:"), "{stdout}");

    let mut child = Command::new(bin)
        .args(["serve", "--port", "0", "--database", path.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line.unwrap_or_default()).is_err() {
                break;
            }
        }
    });
    let stderr_thread = thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut text);
        text
    });
    let mut guard = KillChild(child);
    let host = wait_for_url(&rx, &mut guard.0, &stderr_thread);
    assert!(host.starts_with("127.0.0.1:"), "{host}");
    let status = http_get(&host, "/api/status");
    assert!(status.contains("200"), "{status}");
    assert!(status.contains("\"state\":\"stopped\""), "{status}");
    let page = http_get(&host, "/");
    assert!(page.contains("id=\"start\""), "{page}");
    assert!(page.contains("id=\"puzzle-list\""), "{page}");
    drop(guard);
    cleanup(&path);
}

#[tokio::test]
async fn stats_api_keeps_engine_only_out_of_skill_buckets() {
    let path = temp_db("stats-api");
    let mut bank = Bank::open(&path).unwrap();
    let mut ids = Vec::new();
    for seed in [11_u64, 22, 33, 44, 55] {
        let mut rng = StdRng::seed_from_u64(seed);
        let puzzle = generate_one(
            &mut rng,
            &GenerateOptions {
                target_clues: Some(81),
            },
        )
        .unwrap();
        ids.push(stored_id(bank.insert_puzzle(&puzzle).unwrap()));
    }
    drop(bank);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let rows = [
        (&ids[0], "game", Some("naked_single")),
        (&ids[1], "game", Some("xy_chain")),
        (&ids[2], "engine_only", Some("naked_single")),
        (&ids[3], "engine_only", Some("dlx_csp")),
    ];
    for (id, solvability, technique) in rows {
        conn.execute(
            "UPDATE puzzles SET solvability = ?2, hardest_technique = ?3 WHERE puzzle_id = ?1",
            params![id, solvability, technique],
        )
        .unwrap();
    }
    // Intake already counted these rows as not stored. Clear the marker so the
    // next open fills puzzle_stats from the classified rows, as an older bank would.
    conn.execute("DELETE FROM schema_meta WHERE key = 'puzzle_stats'", [])
        .unwrap();
    drop(conn);

    let server = server(&path);
    let (status, stats) = call_json(&server, "GET", "/api/stats", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stats["total"], 5);
    let techniques = stats["techniques"].as_array().expect("techniques");
    assert_eq!(techniques.len(), 32);
    assert_eq!(techniques[0]["skill_id"], "full_house");
    assert_eq!(techniques.last().unwrap()["skill_id"], "xy_chain");
    let count = |id: &str| {
        techniques
            .iter()
            .find(|row| row["skill_id"] == id)
            .unwrap_or_else(|| panic!("missing {id}"))["count"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(count("naked_single"), 1);
    assert_eq!(count("xy_chain"), 1);
    assert_eq!(count("full_house"), 0);
    assert!(techniques.iter().all(|row| row["skill_id"] != "dlx_csp"));
    assert_eq!(stats["unsolved_by_skills"], 2);
    assert_eq!(stats["not_stored"], 1);
    let summed = techniques
        .iter()
        .map(|row| row["count"].as_i64().unwrap())
        .sum::<i64>()
        + stats["unsolved_by_skills"].as_i64().unwrap()
        + stats["not_stored"].as_i64().unwrap();
    assert_eq!(summed, stats["total"].as_i64().unwrap());
    drop(server);
    cleanup(&path);
}

#[tokio::test]
async fn stats_class_list_reuses_puzzle_pages() {
    let path = temp_db("class-list");
    let mut bank = Bank::open(&path).unwrap();
    let mut ids = Vec::new();
    for seed in [11_u64, 22, 33, 44, 55, 66] {
        let mut rng = StdRng::seed_from_u64(seed);
        let puzzle = generate_one(
            &mut rng,
            &GenerateOptions {
                target_clues: Some(81),
            },
        )
        .unwrap();
        ids.push(stored_id(bank.insert_puzzle(&puzzle).unwrap()));
    }
    bank.insert_step(&ids[0], &sample_step()).unwrap();
    drop(bank);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let rows = [
        (
            &ids[0],
            "2024-06-01T00:00:00Z",
            Some("game"),
            Some("naked_single"),
        ),
        (
            &ids[1],
            "2024-06-02T00:00:00Z",
            Some("game"),
            Some("xy_chain"),
        ),
        (
            &ids[2],
            "2024-06-03T00:00:00Z",
            Some("engine_only"),
            Some("naked_single"),
        ),
        (
            &ids[3],
            "2024-06-04T00:00:00Z",
            Some("engine_only"),
            Some("dlx_csp"),
        ),
        (&ids[4], "2024-06-05T00:00:00Z", Some("game"), None),
        (
            &ids[5],
            "2024-06-06T00:00:00Z",
            Some("appendix"),
            Some("naked_single"),
        ),
    ];
    for (id, created, solvability, technique) in rows {
        conn.execute(
            "UPDATE puzzles
             SET created_at = ?2, solvability = ?3, hardest_technique = ?4
             WHERE puzzle_id = ?1",
            params![id, created, solvability, technique],
        )
        .unwrap();
    }
    conn.execute("DELETE FROM schema_meta WHERE key = 'puzzle_stats'", [])
        .unwrap();
    drop(conn);

    let server = server(&path);
    let (status, naked) = call_json(
        &server,
        "GET",
        "/api/puzzles?classification=naked_single&limit=500",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{naked}");
    assert_eq!(naked["limit"], 100);
    assert_eq!(naked["total"], 1);
    assert_eq!(naked["puzzles"].as_array().unwrap().len(), 1);
    assert_eq!(naked["puzzles"][0]["puzzle_id"], ids[0]);
    assert_eq!(naked["puzzles"][0]["step_count"], 1);
    assert_eq!(naked["puzzles"][0]["solvability"], "game");

    let (status, unsolved) = call_json(
        &server,
        "GET",
        "/api/puzzles?classification=unsolved_by_skills&limit=1&offset=0",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unsolved}");
    assert_eq!(unsolved["total"], 2);
    assert_eq!(unsolved["limit"], 1);
    assert_eq!(unsolved["puzzles"].as_array().unwrap().len(), 1);
    assert_eq!(unsolved["puzzles"][0]["puzzle_id"], ids[3]);
    let (status, older) = call_json(
        &server,
        "GET",
        "/api/puzzles?classification=unsolved_by_skills&limit=1&offset=1",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{older}");
    assert_eq!(older["puzzles"][0]["puzzle_id"], ids[2]);

    let (status, missing) = call_json(
        &server,
        "GET",
        "/api/puzzles?classification=not_stored&limit=100",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{missing}");
    assert_eq!(missing["total"], 2);
    assert_eq!(missing["limit"], 100);
    let stored_ids = missing["puzzles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["puzzle_id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(stored_ids, vec![ids[5].as_str(), ids[4].as_str()]);

    let (status, empty) = call_json(
        &server,
        "GET",
        "/api/puzzles?classification=full_house&limit=100",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["puzzles"].as_array().unwrap().len(), 0);

    let (status, rejected) =
        call_json(&server, "GET", "/api/puzzles?classification=dlx_csp", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(rejected["error"]
        .as_str()
        .unwrap()
        .contains("classification"));

    drop(server);
    cleanup(&path);
}

fn wait_for_url(
    rx: &mpsc::Receiver<String>,
    child: &mut Child,
    stderr_thread: &thread::JoinHandle<String>,
) -> String {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                if let Some(url) = line.strip_prefix("open http://") {
                    return url.trim().to_string();
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if child.try_wait().ok().flatten().is_some() {
                    break;
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let stderr = if stderr_thread.is_finished() {
        "stderr thread finished".to_string()
    } else {
        "server exited before printing a URL".to_string()
    };
    panic!("server did not print its URL ({stderr})");
}

fn http_get(host: &str, path: &str) -> String {
    let mut stream = TcpStream::connect(host).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut body = String::new();
    stream.read_to_string(&mut body).unwrap();
    body
}

struct KillChild(Child);

impl Drop for KillChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
