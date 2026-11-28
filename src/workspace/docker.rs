use super::{
    Workspace,
    cleanup::{self, Inventory, Receipt, Role},
    writable,
};
use crate::{package::Docker, storage};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

const BRIDGE: &str = include_str!("file_bridge.py");
const HOST: &str = if cfg!(windows) {
    "npipe:////./pipe/docker_engine"
} else {
    "unix:///var/run/docker.sock"
};
async fn bounded(stream: impl AsyncRead + Unpin, cap: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream.take(cap as u64 + 1).read_to_end(&mut bytes).await?;
    ensure!(bytes.len() <= cap, "Docker output exceeded {cap} bytes");
    Ok(bytes)
}
async fn docker(args: &[&str], stdin: &[u8], cap: usize) -> Result<(bool, Vec<u8>, Vec<u8>)> {
    #[cfg(windows)]
    let binary = [
        ("ProgramFiles", r"Docker\Docker\resources\bin\docker.exe"),
        (
            "LOCALAPPDATA",
            r"Programs\DockerDesktop\resources\bin\docker.exe",
        ),
    ]
    .iter()
    .filter_map(|(var, suffix)| {
        std::env::var_os(var).map(|v| std::path::PathBuf::from(v).join(suffix))
    })
    .find(|p| p.is_file())
    .unwrap_or_else(|| "docker".into());
    #[cfg(not(windows))]
    let binary = "docker";
    let mut cmd = Command::new(binary);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW: Docker is a piped helper of the native GUI.
    let mut child = cmd
        .args(["--host", HOST])
        .args(args)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("start Docker CLI on local engine")?;
    let mut writer = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let write = async move {
        writer.write_all(stdin).await?;
        writer.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    };
    let ((), out, err) = tokio::try_join!(write, bounded(stdout, cap), bounded(stderr, cap))?;
    let status = child.wait().await?;
    let err = if !status.success() && err.is_empty() {
        format!(
            "{} returned {status} without a diagnostic",
            args.first().copied().unwrap_or("docker")
        )
        .into_bytes()
    } else {
        err
    };
    Ok((status.success(), out, err))
}
async fn control(args: &[&str]) -> Result<Vec<u8>> {
    let (ok, out, err) = timeout(Duration::from_secs(15), docker(args, &[], 256 * 1024))
        .await
        .context("Docker control timeout")??;
    ensure!(ok, "Docker: {}", String::from_utf8_lossy(&err));
    Ok(out)
}
fn canonical_repo(repo: &str) -> String {
    let first = repo.split('/').next().unwrap_or(repo);
    if !repo.contains('/') {
        format!("docker.io/library/{repo}")
    } else if !first.contains(['.', ':']) && first != "localhost" {
        format!("docker.io/{repo}")
    } else {
        repo.into()
    }
}
pub async fn inspect_image(d: &Docker) -> Result<Value> {
    let (repository, digest) = d.image.rsplit_once('@').context("pinned image required")?;
    // Imported OCI images may only be addressable by local ID until the daemon resolves a repository alias.
    // Accept the local ID only with the registered repository AND digest in RepoDigests.
    let local = control(&["image", "inspect", digest])
        .await
        .ok()
        .and_then(|bytes| {
            let v: Value = serde_json::from_slice(&bytes).ok()?;
            v[0]["RepoDigests"]
                .as_array()?
                .iter()
                .any(|x| {
                    x.as_str()
                        .and_then(|x| x.rsplit_once('@'))
                        .is_some_and(|(repo, sha)| {
                            canonical_repo(repo) == canonical_repo(repository) && sha == digest
                        })
                })
                .then_some(bytes)
        });
    let bytes = match local {
        Some(bytes) => bytes,
        None => control(&["image", "inspect", &d.image]).await?,
    };
    let v: Value = serde_json::from_slice(&bytes)?;
    let img = &v[0];
    ensure!(
        img["Os"] == "linux" && img["Config"]["Volumes"].is_null(),
        "requires Linux image without implicit volumes"
    );
    Ok(json!({"image":d.image,"image_id":img["Id"],"architecture":img["Architecture"]}))
}
fn inspect_reports_absence(role: Role, selector: &str, diagnostic: &str) -> bool {
    let line = diagnostic.trim().to_ascii_lowercase();
    let body = line
        .strip_prefix("error response from daemon: ")
        .or_else(|| line.strip_prefix("error: "))
        .unwrap_or(&line);
    let kind = if role == Role::Volume {
        "volume"
    } else {
        "container"
    };
    body == format!("no such {kind}: {selector}")
        || body == format!("no such object: {selector}")
        || (role == Role::Volume && body == format!("get {selector}: no such volume"))
}

pub struct LocalEngine;
#[async_trait]
impl Inventory for LocalEngine {
    async fn inspect(&self, role: Role, selector: &str) -> Result<Option<Value>> {
        let kind = if role == Role::Volume {
            "volume"
        } else {
            "container"
        };
        let (ok, out, err) = timeout(
            Duration::from_secs(15),
            docker(&[kind, "inspect", selector], &[], 256 * 1024),
        )
        .await??;
        if !ok {
            let error = String::from_utf8_lossy(&err);
            if inspect_reports_absence(role, selector, &error) {
                return Ok(None);
            }
            anyhow::bail!("local engine inspect: {error}");
        }
        let rows: Vec<Value> = serde_json::from_slice(&out)?;
        ensure!(rows.len() == 1, "ambiguous Docker resource");
        Ok(rows.into_iter().next())
    }
    async fn remove(&self, role: Role, id: &str) -> Result<()> {
        if role == Role::Volume {
            control(&["volume", "rm", id]).await?;
        } else {
            control(&["container", "rm", "-f", "-v", id]).await?;
        }
        Ok(())
    }
}
pub async fn legacy_absent(run: &str) -> Result<()> {
    let name = format!("hexa-{}", run.to_ascii_lowercase());
    ensure!(
        LocalEngine.inspect(Role::Writer, &name).await?.is_none(),
        "legacy container is present; ownership requires operator verification"
    );
    Ok(())
}
fn parse_tasks(raw: &[u8]) -> Result<Vec<u64>> {
    let text = std::str::from_utf8(raw)?;
    let mut lines = text.lines();
    ensure!(
        lines.next().map(str::trim) == Some("PID"),
        "unexpected process inventory"
    );
    Ok(lines.map(|x| x.trim().parse()).collect::<Result<_, _>>()?)
}

fn require_idle(raw: &[u8], pid: u64) -> Result<Vec<u64>> {
    let tasks = parse_tasks(raw)?;
    ensure!(
        tasks.as_slice() == [pid],
        "command left a running process; terminal collection requires stopping the writer"
    );
    Ok(tasks)
}
fn require_exited(state: &Value) -> Result<()> {
    ensure!(
        state["Running"] == false && state["Pid"] == 0 && state["Status"] == "exited",
        "writer termination unconfirmed"
    );
    Ok(())
}
pub struct DockerWorkspace {
    receipt: Receipt,
    dir: PathBuf,
    source: PathBuf,
    d: Docker,
    local_image_id: String,
    reader: String,
    writer: String,
    init_pid: u64,
    sealed: AtomicBool,
}
impl DockerWorkspace {
    pub fn new(receipt: Receipt, dir: PathBuf, source: PathBuf, d: Docker) -> Self {
        Self {
            receipt,
            dir,
            source,
            d,
            local_image_id: String::new(),
            reader: String::new(),
            writer: String::new(),
            init_pid: 0,
            sealed: AtomicBool::new(false),
        }
    }
    fn ensure_writable(&self) -> Result<()> {
        ensure!(
            !self.writer.is_empty() && !self.sealed.load(Ordering::Acquire),
            "writer unavailable or sealed"
        );
        Ok(())
    }
    async fn create_resource(&mut self, role: Role, mut args: Vec<String>) -> Result<String> {
        let name = self.receipt.name(role);
        for (key, v) in [
            ("run", self.receipt.run_id.as_str()),
            ("owner", &self.receipt.owner),
            ("role", role.label()),
        ] {
            args.extend(["--label".into(), format!("hexa.{key}={v}")]);
        }
        if role == Role::Volume {
            args.push(name.clone());
        } else {
            args.extend([
                "--name".into(),
                name.clone(),
                "--entrypoint".into(),
                "python3".into(),
                self.local_image_id.clone(),
                "-I".into(),
                "-B".into(),
                "-c".into(),
                "import time; time.sleep(86520)".into(),
            ]);
        }
        self.receipt.begin_create(role, &self.dir)?;
        let raw = control(&args.iter().map(String::as_str).collect::<Vec<_>>()).await?;
        let id = std::str::from_utf8(&raw)?.trim().to_owned();
        let info = LocalEngine
            .inspect(role, &id)
            .await?
            .context("created resource missing")?;
        ensure!(
            self.receipt.verify(role, &info)? == id,
            "create response identity mismatch"
        );
        self.receipt.confirmed(role, id.clone(), &self.dir)?;
        Ok(id)
    }
    async fn bridge(&self, req: Value, cap: usize) -> Result<Value> {
        let target = if self.sealed.load(Ordering::Acquire) {
            &self.reader
        } else {
            &self.writer
        };
        ensure!(!target.is_empty(), "workspace not initialized");
        let (ok, out, err) = docker(
            &["exec", "-i", target, "python3", "-I", "-B", "-c", BRIDGE],
            &serde_json::to_vec(&req)?,
            cap.max(16384),
        )
        .await?;
        ensure!(ok, "workspace operation: {}", String::from_utf8_lossy(&err));
        Ok(serde_json::from_slice(&out)?)
    }
}
#[async_trait]
impl Workspace for DockerWorkspace {
    async fn create(&mut self) -> Result<Value> {
        let img = inspect_image(&self.d).await?;
        self.local_image_id = img["image_id"]
            .as_str()
            .context("missing local image ID")?
            .to_owned();
        let source = self
            .source
            .to_str()
            .context("invalid source path")?
            .trim_start_matches(r"\\?\");
        ensure!(!source.contains([',', '"']), "unsupported bind path");
        let inputs = format!("type=bind,source={source},target=/work/inputs,readonly");
        let options = format!("size={}m,mode=1777,nosuid,nodev", self.d.disk_mb);
        let mut opts: Vec<String> = [
            "volume",
            "create",
            "--driver",
            "local",
            "--opt",
            "type=tmpfs",
            "--opt",
            "device=tmpfs",
            "--opt",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        opts.push(format!("o={options}"));
        let volume = self.create_resource(Role::Volume, opts).await?;
        let v = LocalEngine
            .inspect(Role::Volume, &volume)
            .await?
            .context("volume missing")?;
        ensure!(
            v["Driver"] == "local"
                && v["Options"]["type"] == "tmpfs"
                && v["Options"]["device"] == "tmpfs"
                && v["Options"]["o"] == options,
            "unexpected volume driver or options"
        );

        let mut views = vec![];
        let probe = "import json,os,sys,platform,importlib.metadata as md; s=open('/proc/self/status').read(); assert os.getuid()==65534 and 'NoNewPrivs:\\t1' in s and int(s.split('CapEff:')[1].split()[0],16)==0; assert os.statvfs('/work/inputs').f_flag & os.ST_RDONLY; a=os.statvfs('/work'); print(json.dumps(dict(device=os.stat('/work').st_dev,capacity=a.f_frsize*a.f_blocks,readonly=bool(a.f_flag & os.ST_RDONLY),python=sys.version,platform=platform.platform(),libraries=sorted((d.metadata['Name'],d.version) for d in md.distributions()))))";
        for role in [Role::Writer, Role::Reader] {
            let ro = role == Role::Reader;
            let share = |total: u64| if ro { total / 4 } else { total - total / 4 };
            let memory_mb = share(u64::from(self.d.memory_mb));
            let mem = format!("{memory_mb}m");
            let pids = share(u64::from(self.d.pids));
            let nano_cpus = share(u64::from(self.d.cpus) * 1_000_000_000);
            let cpus = nano_cpus as f64 / 1e9;
            let mount = format!(
                "type=volume,source={volume},target=/work,volume-nocopy{}",
                if ro { ",readonly" } else { "" }
            );
            let args = [
                "create",
                "--pull=never",
                "--no-healthcheck",
                "--restart=no",
                "--network",
                "none",
                "--read-only",
                "--user",
                "65534:65534",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--ipc=none",
                "--log-driver",
                "none",
                "--memory",
                &mem,
                "--memory-swap",
                &mem,
                "--cpus",
                &cpus.to_string(),
                "--pids-limit",
                &pids.to_string(),
                "--mount",
                &mount,
                "--mount",
                &inputs,
                "--workdir",
                "/work",
            ]
            .into_iter()
            .map(String::from)
            .collect();
            let id = self.create_resource(role, args).await?;
            control(&["start", &id]).await?;
            let c = LocalEngine
                .inspect(role, &id)
                .await?
                .context("container missing after start")?;
            self.receipt.verify(role, &c)?;
            let h = &c["HostConfig"];
            ensure!(
                c["State"]["Running"] == true
                    && h["NetworkMode"] == "none"
                    && h["ReadonlyRootfs"] == true
                    && h["Privileged"] == false
                    && c["Config"]["User"] == "65534:65534"
                    && h["Memory"] == memory_mb * 1048576
                    && h["MemorySwap"] == h["Memory"]
                    && h["PidsLimit"] == pids
                    && h["NanoCpus"] == nano_cpus,
                "container policy verification failed"
            );
            let mounts = c["Mounts"].as_array().context("mount inventory missing")?;
            ensure!(
                mounts.len() == 2
                    && mounts.iter().any(|m| m["Destination"] == "/work/inputs"
                        && m["Type"] == "bind"
                        && m["RW"] == false)
                    && mounts.iter().any(|m| m["Destination"] == "/work"
                        && m["Type"] == "volume"
                        && m["Name"] == volume
                        && m["RW"] == !ro),
                "unexpected mount"
            );
            let runtime: Value = serde_json::from_slice(
                &control(&["exec", &id, "python3", "-I", "-B", "-c", probe]).await?,
            )?;
            ensure!(
                runtime["readonly"] == ro
                    && runtime["capacity"] == u64::from(self.d.disk_mb) * 1048576,
                "workspace mount flags or capacity incorrect"
            );
            if ro {
                self.reader = id.clone();
            } else {
                self.writer = id.clone();
                self.init_pid = c["State"]["Pid"].as_u64().context("missing writer PID")?;
            }
            views.push(json!({"role":role,"id":id,"runtime":runtime,"mounts":mounts,"limits":h}));
        }
        ensure!(
            views[0]["runtime"]["device"] == views[1]["runtime"]["device"],
            "workspace mount devices differ"
        );
        Ok(
            json!({"backend":"docker","container":self.writer,"volume":volume,"image":img,"runtime":views[0]["runtime"],"limits":self.d,"views":views}),
        )
    }
    async fn seal(&self) -> Result<Value> {
        ensure!(
            !self.writer.is_empty() && !self.reader.is_empty(),
            "no verified writer and reader"
        );
        let read = LocalEngine
            .inspect(Role::Reader, &self.reader)
            .await?
            .context("collector disappeared")?;
        self.receipt.verify(Role::Reader, &read)?;
        ensure!(
            read["State"]["Running"] == true,
            "collector is not holding tmpfs"
        );
        let volume = self.receipt.name(Role::Volume);
        let attached = control(&[
            "ps",
            "-a",
            "--no-trunc",
            "--filter",
            &format!("volume={volume}"),
            "--format",
            "{{.ID}}",
        ])
        .await?;
        let attached = std::str::from_utf8(&attached)?
            .lines()
            .collect::<std::collections::BTreeSet<_>>();
        ensure!(
            attached
                == [self.writer.as_str(), self.reader.as_str()]
                    .into_iter()
                    .collect(),
            "unexpected volume consumer"
        );
        control(&["stop", "--time", "0", &self.writer]).await?;
        let stopped = LocalEngine
            .inspect(Role::Writer, &self.writer)
            .await?
            .context("writer disappeared during seal")?;
        self.receipt.verify(Role::Writer, &stopped)?;
        require_exited(&stopped["State"])?;
        self.sealed.store(true, Ordering::Release);
        Ok(
            json!({"method":"stopped_writer_readonly_tmpfs_collector","writer":self.writer,"reader":self.reader,"volume":volume,"writer_state":stopped["State"],"attached":attached}),
        )
    }
    async fn stage_inputs(&self, out: &str) -> Result<()> {
        self.bridge(json!({"op":"mkdir","path":out}), 1024).await?;
        Ok(())
    }
    async fn list(&self, p: &str) -> Result<Vec<String>> {
        if !p.is_empty() {
            storage::relative(p)?;
        }
        let list: Vec<String> = serde_json::from_value(
            self.bridge(json!({"op":"list","path":p}), 4 * 1024 * 1024)
                .await?,
        )?;
        for name in &list {
            storage::relative(name)?;
        }
        Ok(list)
    }
    async fn read(&self, p: &str, cap: usize) -> Result<Vec<u8>> {
        storage::relative(p)?;
        let v = self
            .bridge(json!({"op":"read","path":p,"cap":cap}), cap * 2 + 32)
            .await?;
        let bytes = STANDARD.decode(v.as_str().context("invalid file bridge reply")?)?;
        ensure!(bytes.len() <= cap, "file exceeded limit");
        Ok(bytes)
    }
    async fn write(&self, p: &str, bytes: &[u8]) -> Result<()> {
        self.ensure_writable()?;
        writable(p)?;
        self.bridge(
            json!({"op":"write","path":p,"data":STANDARD.encode(bytes)}),
            1024,
        )
        .await?;
        Ok(())
    }
    async fn execute(&self, command: &str, cap: usize) -> Result<Value> {
        self.ensure_writable()?;
        let (ok, out, err) = docker(
            &["exec", "-i", &self.writer, "/bin/sh", "-s"],
            command.as_bytes(),
            cap,
        )
        .await?;
        ensure!(
            out.len() + err.len() <= cap,
            "combined output exceeded limit"
        );
        let top = control(&["top", &self.writer, "-eo", "pid"]).await?;
        let tasks = require_idle(&top, self.init_pid)?;
        Ok(
            json!({"remaining_pids":tasks,"success":ok,"stdout":String::from_utf8_lossy(&out),"stderr":String::from_utf8_lossy(&err)}),
        )
    }

    async fn cancel(&mut self) -> Result<()> {
        self.cleanup().await
    }
    async fn cleanup(&mut self) -> Result<()> {
        cleanup::reconcile(&self.dir, &self.receipt.run_id, &LocalEngine).await
    }
}

#[cfg(test)]
mod barrier_tests {
    use super::*;
    #[test]
    fn docker_absence_diagnostics_must_identify_the_inspected_resource() {
        let message = "Error response from daemon: get hexa-volume: no such volume\n";
        assert!(inspect_reports_absence(
            Role::Volume,
            "hexa-volume",
            message
        ));
        assert!(!inspect_reports_absence(Role::Volume, "other", message));
        assert!(!inspect_reports_absence(
            Role::Writer,
            "hexa-volume",
            message
        ));
        assert!(inspect_reports_absence(
            Role::Writer,
            "abc",
            "Error: No such container: abc"
        ));
        assert!(inspect_reports_absence(
            Role::Volume,
            "abc",
            "Error: No such volume: abc"
        ));
        assert!(!inspect_reports_absence(
            Role::Volume,
            "abc",
            "permission denied: no such volume: abc"
        ));
        assert!(!inspect_reports_absence(
            Role::Reader,
            "abc",
            "error: no such container: abc\ntransport error"
        ));
    }

    #[test]
    fn residual_process_or_unconfirmed_exit_blocks_publication() {
        assert!(require_idle(b"PID\n14\n19\n", 14).is_err());
        assert!(require_idle(b"PID\n", 14).is_err());
        assert_eq!(require_idle(b"PID\n14\n", 14).unwrap(), [14]);
        for state in [
            json!({"Running":true,"Pid":11,"Status":"running"}),
            json!({"Running":false,"Pid":11,"Status":"exited"}),
            json!({}),
            json!({"Running":false,"Pid":0,"Status":"restarting"}),
        ] {
            assert!(require_exited(&state).is_err());
        }
        assert!(require_exited(&json!({"Running":false,"Pid":0,"Status":"exited"})).is_ok());
    }
}
