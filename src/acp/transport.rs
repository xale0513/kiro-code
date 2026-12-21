use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;

use crate::config::EnginePreference;

#[derive(Debug, Clone)]
pub struct SpawnOptions {
    pub kiro_bin: String,
    pub engine: EnginePreference,
    pub workspace_trust: String,
    pub v2_agent: Option<String>,
    pub v2_model: Option<String>,
    pub v2_effort: Option<String>,
    pub v2_trust_all: bool,
    pub v2_trust_tools: Option<String>,
}

#[derive(Debug)]
pub enum WireInbound {
    StdoutLine(String),
    StderrLine(String),
}

pub struct AcpProcess {
    child: Child,
    pgid: Option<i32>,
    stdin_tx: mpsc::UnboundedSender<String>,
}

impl AcpProcess {
    pub fn spawn(cwd: &Path, opts: &SpawnOptions) -> Result<(Self, mpsc::UnboundedReceiver<WireInbound>)> {
        let mut cmd = Command::new(&opts.kiro_bin);
        cmd.arg("acp");
        match opts.engine {
            EnginePreference::V3 => {
                cmd.arg("--agent-engine").arg("v3");
                if !opts.workspace_trust.is_empty() {
                    cmd.arg("--workspace-trust").arg(&opts.workspace_trust);
                }
            }
            EnginePreference::V2 => {
                cmd.arg("--agent-engine").arg("v2");
                if let Some(agent) = &opts.v2_agent
                    && !agent.is_empty()
                {
                    cmd.arg("--agent").arg(agent);
                }
                if let Some(model) = &opts.v2_model
                    && !model.is_empty()
                {
                    cmd.arg("--model").arg(model);
                }
                if let Some(effort) = &opts.v2_effort
                    && !effort.is_empty()
                {
                    cmd.arg("--effort").arg(effort);
                }
                if opts.v2_trust_all {
                    cmd.arg("--trust-all-tools");
                } else if let Some(tools) = &opts.v2_trust_tools
                    && !tools.is_empty()
                {
                    cmd.arg("--trust-tools").arg(tools);
                }
            }
        }

        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                // Place kiro-cli acp and its child MCP servers into their own process group.
                libc::setpgid(0, 0);
                Ok(())
            });
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn `{}` in {}", opts.kiro_bin, cwd.display()))?;

        let pgid = child.id().map(|pid| pid as i32);
        let stdin: ChildStdin = child.stdin.take().context("missing child stdin")?;
        let stdout = child.stdout.take().context("missing child stdout")?;
        let stderr = child.stderr.take().context("missing child stderr")?;

        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<String>();
        let (wire_tx, wire_rx) = mpsc::unbounded_channel::<WireInbound>();

        tokio::spawn(async move {
            let mut writer = stdin;
            while let Some(mut line) = stdin_rx.recv().await {
                if !line.ends_with('\n') {
                    line.push('\n');
                }
                if writer.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if writer.flush().await.is_err() {
                    break;
                }
            }
        });

        let out_tx = wire_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if out_tx.send(WireInbound::StdoutLine(line)).is_err() {
                    break;
                }
            }
        });

        let err_tx = wire_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if err_tx.send(WireInbound::StderrLine(line)).is_err() {
                    break;
                }
            }
        });

        Ok((
            Self {
                child,
                pgid,
                stdin_tx,
            },
            wire_rx,
        ))
    }

    pub fn send_line(&self, json_line: String) -> Result<()> {
        self.stdin_tx
            .send(json_line)
            .map_err(|_| anyhow::anyhow!("ACP stdin channel closed"))
    }

    pub async fn try_wait(&mut self) -> Option<Option<i32>> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) => None,
            Err(_) => Some(None),
        }
    }

    pub async fn shutdown(&mut self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid
            && pgid > 1
        {
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
        }
        let _ = tokio::time::timeout(std::time::Duration::from_millis(350), self.child.wait()).await;
        #[cfg(unix)]
        if let Some(pgid) = self.pgid
            && pgid > 1
        {
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
        let _ = self.child.kill().await;
    }
}

impl Drop for AcpProcess {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid
            && pgid > 1
        {
            unsafe {
                libc::kill(-pgid, libc::SIGTERM);
            }
        }
    }
}
