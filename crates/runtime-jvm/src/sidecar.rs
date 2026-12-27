use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};
use uee_core::UeeError;

#[derive(Debug, Serialize)]
struct SidecarRequest<'a> {
    id: u64,
    method: &'a str,
    args: Value,
}

#[derive(Debug, Deserialize)]
struct SidecarResponse {
    id: u64,
    #[serde(default)]
    success: Option<bool>,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
}

type PendingMap = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, UeeError>>>>>;

const MAX_SIDECAR_LOGS: usize = 200;
const MAX_ERROR_LOG_TAIL: usize = 8;

fn push_log(logs: &Mutex<VecDeque<String>>, line: String) {
    let mut guard = logs.lock().expect("logs lock poisoned");
    while guard.len() >= MAX_SIDECAR_LOGS {
        guard.pop_front();
    }
    guard.push_back(line);
}

/// Isolated JVM sidecar subprocess communicating via NDJSON over `stdin`/`stdout`.
pub struct SidecarProcess {
    plugin_id: String,
    stdin: AsyncMutex<Option<ChildStdin>>,
    pending: PendingMap,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    logs: Arc<Mutex<VecDeque<String>>>,
    child: AsyncMutex<Option<Child>>,
    stdout_task: Mutex<Option<JoinHandle<()>>>,
    stderr_task: Mutex<Option<JoinHandle<()>>>,
}

impl SidecarProcess {
    /// Spawns a new sidecar subprocess with piped `stdin`/`stdout`/`stderr` and starts background readers.
    pub fn spawn(
        plugin_id: String,
        command: &str,
        args: &[String],
        working_dir: &Path,
    ) -> Result<Self, UeeError> {
        let mut cmd = Command::new(command);
        cmd.args(args)
            .current_dir(working_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                UeeError::Internal(format!(
                    "JVM runtime executable '{command}' was not found on PATH (required for '{plugin_id}'). Install Java 21+ to run JVM extensions."
                ))
            } else {
                UeeError::Internal(format!(
                    "Failed spawning JVM sidecar '{command}' for '{plugin_id}': {e}"
                ))
            }
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            UeeError::Internal(format!("Missing stdin pipe for sidecar '{plugin_id}'"))
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            UeeError::Internal(format!("Missing stdout pipe for sidecar '{plugin_id}'"))
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            UeeError::Internal(format!("Missing stderr pipe for sidecar '{plugin_id}'"))
        })?;

        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let logs = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_SIDECAR_LOGS)));
        push_log(
            &logs,
            format!("[lifecycle] Spawned sidecar '{plugin_id}' ({command})"),
        );

        let stdout_task = {
            let pending = pending.clone();
            let alive = alive.clone();
            let logs = logs.clone();
            let pid = plugin_id.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf).await {
                        Ok(0) => {
                            debug!(plugin_id = %pid, "JVM sidecar stdout closed (EOF)");
                            push_log(&logs, format!("[lifecycle] Sidecar '{pid}' exited (stdout EOF)"));
                            break;
                        }
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf);
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            match serde_json::from_str::<SidecarResponse>(trimmed) {
                                Ok(resp) => {
                                    let tx = pending
                                        .lock()
                                        .expect("pending lock poisoned")
                                        .remove(&resp.id);
                                    if let Some(tx) = tx {
                                        let outcome = parse_sidecar_response(resp);
                                        let _ = tx.send(outcome);
                                    } else {
                                        debug!(plugin_id = %pid, id = resp.id, "Ignoring sidecar response for unknown/timed-out request id");
                                    }
                                }
                                Err(err) => {
                                    debug!(plugin_id = %pid, line = %trimmed, error = %err, "Non-JSON stdout line from JVM sidecar");
                                    push_log(&logs, format!("[stdout] {trimmed}"));
                                }
                            }
                        }
                        Err(err) => {
                            warn!(plugin_id = %pid, error = %err, "Error reading JVM sidecar stdout");
                            push_log(
                                &logs,
                                format!("[lifecycle] Sidecar '{pid}' stdout error: {err}"),
                            );
                            break;
                        }
                    }
                }

                alive.store(false, Ordering::SeqCst);
                let mut guard = pending.lock().expect("pending lock poisoned");
                for (_, tx) in guard.drain() {
                    let _ = tx.send(Err(UeeError::Internal(format!(
                        "JVM sidecar for '{pid}' exited unexpectedly"
                    ))));
                }
            })
        };

        let stderr_task = {
            let pid = plugin_id.clone();
            let logs = logs.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf);
                            let trimmed = line.trim_end();
                            if !trimmed.trim().is_empty() {
                                warn!(plugin_id = %pid, "[jvm-sidecar stderr] {trimmed}");
                                push_log(&logs, trimmed.to_string());
                            }
                        }
                    }
                }
            })
        };

        Ok(Self {
            plugin_id,
            stdin: AsyncMutex::new(Some(stdin)),
            pending,
            next_id: AtomicU64::new(1),
            alive,
            logs,
            child: AsyncMutex::new(Some(child)),
            stdout_task: Mutex::new(Some(stdout_task)),
            stderr_task: Mutex::new(Some(stderr_task)),
        })
    }

    /// Returns `true` if the sidecar stdout reader is still active.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Returns up to the last 200 captured stderr and lifecycle log lines for this sidecar.
    pub fn recent_logs(&self) -> Vec<String> {
        self.logs
            .lock()
            .expect("logs lock poisoned")
            .iter()
            .cloned()
            .collect()
    }

    fn format_exit_error(&self, base: String) -> UeeError {
        let guard = self.logs.lock().expect("logs lock poisoned");
        let tail: Vec<&str> = guard
            .iter()
            .rev()
            .take(MAX_ERROR_LOG_TAIL)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(String::as_str)
            .collect();
        if tail.is_empty() {
            UeeError::Internal(base)
        } else {
            UeeError::Internal(format!("{base}\nRecent sidecar logs:\n{}", tail.join("\n")))
        }
    }

    /// Sends an NDJSON request to the sidecar and awaits the matching response up to `timeout`.
    pub async fn invoke(
        &self,
        method: &str,
        args: Value,
        timeout: Duration,
        cancel_token: &CancellationToken,
    ) -> Result<Value, UeeError> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(self.format_exit_error(format!(
                "JVM sidecar for '{}' exited unexpectedly",
                self.plugin_id
            )));
        }

        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .expect("pending lock poisoned")
            .insert(id, tx);

        let payload = serde_json::to_string(&SidecarRequest { id, method, args })
            .map_err(|e| UeeError::Internal(format!("Failed serializing sidecar request: {e}")))?;

        {
            let mut stdin_guard = self.stdin.lock().await;
            let Some(stdin) = stdin_guard.as_mut() else {
                self.pending
                    .lock()
                    .expect("pending lock poisoned")
                    .remove(&id);
                return Err(UeeError::Internal(format!(
                    "JVM sidecar stdin for '{}' is closed",
                    self.plugin_id
                )));
            };
            if let Err(err) = stdin.write_all(payload.as_bytes()).await {
                self.handle_write_failure(id);
                return Err(UeeError::Internal(format!(
                    "Failed writing to JVM sidecar '{}': {err}",
                    self.plugin_id
                )));
            }
            if let Err(err) = stdin.write_all(b"\n").await {
                self.handle_write_failure(id);
                return Err(UeeError::Internal(format!(
                    "Failed writing newline to JVM sidecar '{}': {err}",
                    self.plugin_id
                )));
            }
            if let Err(err) = stdin.flush().await {
                self.handle_write_failure(id);
                return Err(UeeError::Internal(format!(
                    "Failed flushing JVM sidecar '{}': {err}",
                    self.plugin_id
                )));
            }
        }

        tokio::select! {
            _ = cancel_token.cancelled() => {
                self.pending.lock().expect("pending lock poisoned").remove(&id);
                Err(UeeError::Timeout(format!(
                    "JVM sidecar invocation '{method}' for '{}' was cancelled",
                    self.plugin_id
                )))
            }
            res = tokio::time::timeout(timeout, rx) => {
                match res {
                    Ok(Ok(Ok(val))) => Ok(val),
                    Ok(Ok(Err(err))) => {
                        if !self.alive.load(Ordering::Acquire) {
                            Err(self.format_exit_error(err.to_string()))
                        } else {
                            Err(err)
                        }
                    }
                    Ok(Err(_)) => Err(self.format_exit_error(format!(
                        "JVM sidecar for '{}' exited before completing '{method}'",
                        self.plugin_id
                    ))),
                    Err(_) => {
                        self.pending.lock().expect("pending lock poisoned").remove(&id);
                        Err(UeeError::Timeout(format!(
                            "JVM sidecar invocation '{method}' for '{}' timed out after {}s",
                            self.plugin_id,
                            timeout.as_secs()
                        )))
                    }
                }
            }
        }
    }

    fn handle_write_failure(&self, id: u64) {
        self.alive.store(false, Ordering::SeqCst);
        self.pending
            .lock()
            .expect("pending lock poisoned")
            .remove(&id);
    }

    /// Cleanly closes stdin, terminates the child process, and aborts reader tasks.
    pub async fn shutdown(&self) {
        self.alive.store(false, Ordering::SeqCst);
        {
            let mut stdin_guard = self.stdin.lock().await;
            stdin_guard.take();
        }
        {
            let mut guard = self.pending.lock().expect("pending lock poisoned");
            for (_, tx) in guard.drain() {
                let _ = tx.send(Err(UeeError::Internal(format!(
                    "JVM sidecar for '{}' was shut down",
                    self.plugin_id
                ))));
            }
        }
        {
            let mut child_guard = self.child.lock().await;
            if let Some(mut child) = child_guard.take() {
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
        }
        if let Some(h) = self.stdout_task.lock().expect("stdout_task poisoned").take() {
            h.abort();
        }
        if let Some(h) = self.stderr_task.lock().expect("stderr_task poisoned").take() {
            h.abort();
        }
    }
}

impl Drop for SidecarProcess {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = self.child.try_lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.start_kill();
            }
        }
        if let Some(h) = self.stdout_task.lock().expect("stdout_task poisoned").take() {
            h.abort();
        }
        if let Some(h) = self.stderr_task.lock().expect("stderr_task poisoned").take() {
            h.abort();
        }
    }
}

fn parse_sidecar_response(resp: SidecarResponse) -> Result<Value, UeeError> {
    if let Some(err_val) = resp.error {
        let msg = match err_val {
            Value::String(s) => s,
            other => other.to_string(),
        };
        return Err(UeeError::Internal(format!("JVM sidecar error: {msg}")));
    }
    if resp.success == Some(false) {
        return Err(UeeError::Internal("JVM sidecar reported failure".into()));
    }
    Ok(resp.data.or(resp.result).unwrap_or(Value::Null))
}
