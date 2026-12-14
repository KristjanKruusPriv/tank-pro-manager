use eframe::egui;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

pub struct Reply {
    pub op: &'static str,
    pub value: Result<Value, String>,
}

pub struct Bridge {
    requests: Sender<(&'static str, Value)>,
    pub replies: Receiver<Reply>,
}

impl Bridge {
    pub fn new(ctx: egui::Context) -> Self {
        let (requests, queue) = mpsc::channel::<(&'static str, Value)>();
        let (answers, replies) = mpsc::channel();
        thread::spawn(move || {
            let mut process = None;
            for (op, args) in queue {
                let value = match process.as_mut() {
                    Some(python) => exchange(python, op, args),
                    None => Python::start().and_then(|mut python| {
                        let response = exchange(&mut python, op, args);
                        process = Some(python);
                        response
                    }),
                };
                if value.is_err() {
                    process = None;
                }
                if answers.send(Reply { op, value }).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { requests, replies }
    }

    pub fn send(&self, op: &'static str, args: Value) -> bool {
        self.requests.send((op, args)).is_ok()
    }
}

struct Python {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Python {
    fn start() -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        if let Ok(gui) = std::env::current_exe() {
            let helper = gui.with_file_name("tankpro-backend");
            if helper.is_file() {
                let mut command = Command::new(helper);
                command.arg("--desktop-bridge");
                return Self::spawn(command).map_err(|error| error.to_string());
            }
        }
        if let Some(executable) = std::env::var_os("TANKPRO_PACKAGED_BACKEND") {
            let mut command = Command::new(executable);
            command.arg("--desktop-bridge");
            return Self::spawn(command).map_err(|error| error.to_string());
        }
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let venv = if cfg!(target_os = "windows") { ".venv/Scripts/python.exe" } else { ".venv/bin/python" };
        let executable = std::env::var_os("TANKPRO_PYTHON").map(PathBuf::from).unwrap_or_else(|| {
            let local = repo.join(venv);
            if local.is_file() { local } else { PathBuf::from("python") }
        });
        let mut command = Command::new(executable);
        command.current_dir(repo).args(["-B", "-u", "-m", "tankpro.desktop", "--desktop-bridge"]);
        Self::spawn(command).map_err(|error| format!("Could not start the Tank Pro Python backend: {error}"))
    }

    fn spawn(mut command: Command) -> std::io::Result<Self> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn()?;
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().expect("piped output"));
        Ok(Self { child, input, output })
    }
}

impl Drop for Python {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.wait();
    }
}

fn exchange(python: &mut Python, op: &str, args: Value) -> Result<Value, String> {
    let input = python.input.as_mut().expect("piped input");
    writeln!(input, "{}", json!({"op": op, "args": args}))
        .and_then(|_| input.flush()).map_err(|error| error.to_string())?;

    let mut line = String::new();
    if python.output.read_line(&mut line).map_err(|error| error.to_string())? == 0 {
        return Err("The Tank Pro backend closed unexpectedly. Check that its Python dependencies are installed.".into());
    }
    serde_json::from_str(&line).map_err(|error| format!("Could not read the Tank Pro backend’s reply. {error}"))
}
