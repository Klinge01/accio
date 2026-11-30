use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct VoiceWorker(Mutex<Option<Process>>);

struct Process {
    _child: Child,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    /// When the last request finished.
    used: std::time::Instant,
}

impl Process {
    fn start() -> Result<Self> {
        let args = accio_core::config::voice_command();
        let (program, args) = args.split_first().context("missing voice helper")?;
        let mut child = Command::new(program)
            .args(args)
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .context("start the MLX voice helper")?;
        Ok(Self {
            input: child.stdin.take().context("voice stdin unavailable")?,
            output: BufReader::new(child.stdout.take().context("voice stdout unavailable")?)
                .lines(),
            _child: child,
            used: std::time::Instant::now(),
        })
    }

    async fn request(
        &mut self,
        request: Value,
        cancel: &CancellationToken,
        mut event: impl FnMut(Value),
    ) -> Result<()> {
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');
        self.input.write_all(&line).await?;
        while let Some(line) = self.output.next_line().await? {
            let value: Value =
                serde_json::from_str(&line).context("invalid voice helper response")?;
            if let Some(error) = value["error"].as_str() {
                bail!("{error}");
            }
            if value["done"] == true {
                return Ok(());
            }
            // Drain the in-flight inference after cancellation so the resident model stays warm.
            if !cancel.is_cancelled() {
                event(value);
            }
        }
        bail!("MLX voice helper stopped")
    }
}

impl VoiceWorker {
    pub async fn request(
        &self,
        request: Value,
        cancel: CancellationToken,
        event: impl FnMut(Value),
    ) -> Result<()> {
        let mut worker = self.0.lock().await;
        if cancel.is_cancelled() {
            return Ok(());
        }
        let process = match worker.as_mut() {
            Some(process) => process,
            None => worker.insert(Process::start()?),
        };
        // Downloads and first-use phonemizer setup can take longer than an inference.
        let setup = matches!(request["op"].as_str(), Some("prepare_stt" | "prepare_tts"));
        let deadline = std::time::Duration::from_secs(if setup { 1800 } else { 300 });
        match tokio::time::timeout(deadline, process.request(request, &cancel, event)).await {
            Ok(Ok(())) => {
                process.used = std::time::Instant::now();
                Ok(())
            }
            Ok(Err(error)) => {
                *worker = None;
                Err(error)
            }
            Err(_) => {
                *worker = None;
                bail!("MLX voice helper timed out")
            }
        }
    }

    /// Stops the helper, and with it frees its model, once nothing has used it for
    /// `after`. A helper that is busy right now is left alone.
    pub fn unload_if_idle(&self, after: std::time::Duration) {
        if let Ok(mut worker) = self.0.try_lock()
            && worker.as_ref().is_some_and(|process| process.used.elapsed() >= after)
        {
            *worker = None;
        }
    }
}
