//! End-to-end tests for M4 persisted jobs and worker lifecycle (#509).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use omera_storage::jobs;
use omera_storage::Database;
use serde_json::{json, Value};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    data_dir: PathBuf,
    db_path: PathBuf,
    watched_dir: PathBuf,
    folder_id: i64,
    library_id: String,
}

fn png_fixture(path: &Path) {
    // A real 1×1 PNG so the scanner can detect and index it.
    const TINY_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0,
        0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 10, b'I', b'D', b'A',
        b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4,
        0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    fs::write(path, TINY_PNG).unwrap();
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("appdata");
    fs::create_dir_all(&data_dir).unwrap();
    let watched_dir = dir.path().join("library");
    fs::create_dir_all(&watched_dir).unwrap();
    png_fixture(&watched_dir.join("avatar.png"));
    let db_path = data_dir.join("omera.db");
    let db = Database::connect(&db_path).unwrap();
    let folder = db
        .add_folder(watched_dir.to_string_lossy().as_ref())
        .unwrap();
    let library_id = db.meta_get("library_id").unwrap().unwrap();
    Fixture {
        _dir: dir,
        data_dir,
        db_path,
        watched_dir,
        folder_id: folder.id,
        library_id,
    }
}

fn run_cli(data_dir: &Path, args: &[&str]) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_omera-cli"))
        .arg("--json")
        .arg("--data-dir")
        .arg(data_dir)
        .args(args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = serde_json::from_str(&stdout).unwrap_or_else(|error| {
        panic!(
            "non-JSON stdout ({error}): {stdout:?}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    (code, value)
}

fn cli_ok(fx: &Fixture, args: &[&str]) -> Value {
    let (code, value) = run_cli(&fx.data_dir, args);
    assert_eq!(code, 0, "unexpected failure for {args:?}: {value}");
    assert_eq!(value["ok"], true);
    value["data"].clone()
}

fn create_scan_job(fx: &Fixture, permissions: &[&str]) -> String {
    let db = Database::open_read_write(&fx.db_path).unwrap();
    let perms: Vec<String> = permissions.iter().map(|value| value.to_string()).collect();
    jobs::create_job(
        &db,
        "scan",
        &json!({ "folder_ids": [fx.folder_id] }),
        &perms,
        Some(&fx.library_id),
    )
    .unwrap()
    .id
}

#[test]
fn worker_runs_a_scan_job_to_completion_and_status_reports_its_result() {
    let fx = fixture();
    let job_id = create_scan_job(&fx, &["ingest"]);

    let status = cli_ok(&fx, &["jobs", "status", &job_id]);
    assert_eq!(status["job"]["state"], "queued");
    assert_eq!(status["job"]["params"]["folder_ids"][0], fx.folder_id);

    let ran = cli_ok(&fx, &["__job-worker", &job_id]);
    assert_eq!(ran["state"], "succeeded");
    assert_eq!(ran["result"]["folders"][0]["folder_id"], fx.folder_id);
    assert_eq!(ran["result"]["folders"][0]["found"], 1);
    assert_eq!(ran["result"]["completed_folder_ids"], json!([fx.folder_id]));

    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(db.count_files(fx.folder_id).unwrap(), 1);

    let status = cli_ok(&fx, &["jobs", "status", &job_id]);
    assert_eq!(status["job"]["state"], "succeeded");
    assert!(status["job"]["finished_at"].is_string());

    let listed = cli_ok(&fx, &["jobs", "list", "--state", "succeeded"]);
    assert_eq!(listed["jobs"].as_array().unwrap().len(), 1);
    let listed_other = cli_ok(&fx, &["jobs", "list", "--type", "export"]);
    assert!(listed_other["jobs"].as_array().unwrap().is_empty());
}

#[test]
fn cancel_is_cooperative_and_a_cancelled_job_stops_before_scanning() {
    let fx = fixture();
    let job_id = create_scan_job(&fx, &["ingest"]);

    let cancelled = cli_ok(&fx, &["jobs", "cancel", &job_id]);
    assert_eq!(cancelled["cancel_requested"], true);
    assert_eq!(cancelled["job"]["cancel_requested"], true);

    let ran = cli_ok(&fx, &["__job-worker", &job_id]);
    assert_eq!(ran["state"], "cancelled");
    let db = Database::open_read_only(&fx.db_path).unwrap();
    assert_eq!(
        db.count_files(fx.folder_id).unwrap(),
        0,
        "no folder was scanned"
    );

    // A cancelled job is resumable and clears the cancel flag.
    let resumed = cli_ok(&fx, &["jobs", "resume", &job_id]);
    assert_eq!(resumed["detached"], false);
    assert_eq!(resumed["job"]["state"], "succeeded");
    assert_eq!(resumed["job"]["cancel_requested"], false);
}

#[test]
fn detached_resume_survives_the_cli_exit_and_the_orphan_is_reported_interrupted() {
    let fx = fixture();
    let job_id = create_scan_job(&fx, &["ingest"]);
    {
        let db = Database::open_read_write(&fx.db_path).unwrap();
        // Simulate a worker that died before finishing.
        jobs::claim_job(&db, &job_id).unwrap();
        db.connection()
            .execute(
                "UPDATE jobs SET state = 'running', owner_pid = 0 WHERE id = ?1",
                [&job_id],
            )
            .unwrap();
    }
    let orphan = cli_ok(&fx, &["jobs", "status", &job_id]);
    assert_eq!(orphan["job"]["state"], "interrupted");
    assert_eq!(orphan["job"]["interrupted"], true);

    let resumed = cli_ok(&fx, &["jobs", "resume", &job_id, "--detach"]);
    assert_eq!(resumed["detached"], true);
    assert!(resumed["worker_pid"].as_u64().unwrap() > 0);

    // The CLI has exited; the detached worker still completes the job.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = cli_ok(&fx, &["jobs", "status", &job_id]);
        let state = status["job"]["state"].as_str().unwrap().to_string();
        if state == "succeeded" {
            assert_eq!(status["job"]["result"]["folders"][0]["found"], 1);
            break;
        }
        assert!(
            state == "queued" || state == "running",
            "unexpected job state {state}: {status}"
        );
        assert!(
            Instant::now() < deadline,
            "detached scan job never finished"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = &fx.watched_dir;
    let _ = &fx.db_path;
}

fn request_line(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn tool_line(id: u64, name: &str, arguments: Value) -> String {
    request_line(
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
}

fn run_mcp(data_dir: &Path, extra_args: &[&str], lines: &[String]) -> Vec<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_omera-cli"));
    command
        .arg("--data-dir")
        .arg(data_dir)
        .arg("mcp")
        .args(extra_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        for line in lines {
            stdin.write_all(line.as_bytes()).unwrap();
            stdin.write_all(b"\n").unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "MCP server failed; stdout: {stdout:?}; stderr: {stderr:?}"
    );
    stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap_or_else(|error| panic!("{error}: {line}"))
        })
        .collect()
}

fn response_by_id(responses: &[Value], id: u64) -> &Value {
    responses
        .iter()
        .find(|response| response["id"] == id)
        .unwrap_or_else(|| panic!("no response for id {id}: {responses:?}"))
}

fn tool_data(response: &Value) -> Value {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response}"
    );
    let result = &response["result"];
    assert_ne!(result["isError"], true, "tool error: {response}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn tool_error_code(response: &Value) -> String {
    assert!(
        response.get("error").is_none(),
        "protocol error: {response}"
    );
    let parsed: Value =
        serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    parsed["error"]["code"].as_str().unwrap().to_string()
}

#[test]
fn mcp_job_tools_require_the_jobs_full_recorded_permission_set() {
    let fx = fixture();
    let job_id = create_scan_job(&fx, &["ingest"]);
    let lines = vec![
        request_line(1, "tools/list", json!({})),
        tool_line(2, "list_jobs", json!({})),
        tool_line(3, "get_job", json!({ "job_id": job_id })),
        tool_line(4, "cancel_job", json!({ "job_id": job_id })),
        tool_line(5, "resume_job", json!({ "job_id": job_id })),
    ];

    // Default read-only server: jobs can be inspected, not cancelled or resumed.
    let responses = run_mcp(&fx.data_dir, &[], &lines);
    let tools = response_by_id(&responses, 1)["result"]["tools"]
        .as_array()
        .unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "list_jobs"));
    assert!(tools.iter().any(|tool| tool["name"] == "cancel_job"));
    let listed = tool_data(response_by_id(&responses, 2));
    assert_eq!(listed["jobs"][0]["id"], job_id);
    assert_eq!(
        tool_data(response_by_id(&responses, 3))["job"]["state"],
        "queued"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 4)),
        "permission_denied"
    );
    assert_eq!(
        tool_error_code(response_by_id(&responses, 5)),
        "permission_denied"
    );

    // A session with organize (but not ingest) still cannot touch the job.
    let responses = run_mcp(&fx.data_dir, &["--allow", "organize"], &lines);
    assert_eq!(
        tool_error_code(response_by_id(&responses, 4)),
        "permission_denied"
    );

    // A session holding the job's full recorded set can cancel and resume it.
    let lines = vec![
        tool_line(1, "cancel_job", json!({ "job_id": job_id })),
        tool_line(
            2,
            "resume_job",
            json!({ "job_id": job_id, "wait_seconds": 20 }),
        ),
        tool_line(3, "get_job", json!({ "job_id": job_id })),
        tool_line(4, "resume_job", json!({ "job_id": job_id })),
    ];
    let responses = run_mcp(&fx.data_dir, &["--allow", "ingest"], &lines);
    let cancelled = tool_data(response_by_id(&responses, 1));
    assert_eq!(cancelled["cancel_requested"], true);
    let resumed = tool_data(response_by_id(&responses, 2));
    assert_eq!(resumed["detached"], true);
    assert_eq!(resumed["timed_out"], false);
    assert_eq!(resumed["job"]["state"], "succeeded");
    let got = tool_data(response_by_id(&responses, 3));
    assert_eq!(got["job"]["state"], "succeeded");
    // A succeeded job cannot be resumed again.
    assert_eq!(
        tool_error_code(response_by_id(&responses, 4)),
        "job_not_resumable"
    );
    let _ = &fx.db_path;
}
