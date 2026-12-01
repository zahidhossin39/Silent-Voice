use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

// Persistent whisper.cpp `whisper-server` process: keeps the STT model loaded
// between dictations, cutting the multi-second model reload out of every
// hotkey release. Mirrors llm/llama.rs. Any failure at any point falls back
// to the one-shot whisper-cli sidecar (whisper.rs), so dictation never breaks.

pub const WHISPER_PORT: u16 = 8090;

/// whisper-server sits in the bundled-resource root beside the whisper DLLs —
/// see paths::bundled_dir for where that is on each OS.
pub(crate) fn server_exe() -> PathBuf {
    crate::system::paths::bundled_dir()
        .join(if cfg!(windows) { "whisper-server.exe" } else { "whisper-server" })
}

#[derive(Default)]
pub struct WhisperServer {
    child: Option<Child>,
    /// model|language|vocab|gpu|threads — any change requires a restart.
    key: Option<String>,
    ready: bool,
}

impl WhisperServer {
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn mark_ready(&mut self) {
        self.ready = true;
    }

    /// Err once the process has quit (crashed loading the model, port taken,
    /// GPU driver fault), so a wait for it can stop now instead of at its timeout.
    pub fn check_alive(&mut self) -> Result<(), String> {
        let Some(child) = self.child.as_mut() else {
            return Err("whisper-server is not running".into());
        };
        match child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => {
                self.child = None;
                self.key = None;
                self.ready = false;
                Err(format!("whisper-server quit while loading ({status})"))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn is_running(&mut self, key: &str) -> bool {
        if self.key.as_deref() != Some(key) {
            return false;
        }
        match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                _ => {
                    self.child = None;
                    self.key = None;
                    false
                }
            },
            None => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        model_path: &Path,
        key: &str,
        threads: u32,
        language: &str,
        vocabulary: &str,
        use_gpu: bool,
    ) -> Result<(), String> {
        self.stop();

        let exe = server_exe();
        if !exe.exists() {
            return Err(format!("whisper-server not found at {}", exe.display()));
        }

        let mut cmd = Command::new(&exe);
        cmd.arg("-m")
            .arg(model_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(WHISPER_PORT.to_string())
            .arg("-t")
            .arg(threads.to_string())
            .arg("-l")
            .arg(if language.is_empty() { "auto" } else { language })
            // Greedy decoding: skips beam search (default 5 candidate beams)
            // for 2-4x faster inference at near-identical accuracy for
            // dictation-length clips.
            .arg("-bs")
            .arg("1")
            // Best-of candidates: single candidate evaluation (default 2).
            .arg("-bo")
            .arg("1")
            // Flash attention: faster attention kernels; whisper.cpp disables
            // it by itself with a warning when the backend lacks support.
            .arg("-fa")
            .current_dir(exe.parent().unwrap_or_else(|| Path::new(".")));
        let vocab = vocabulary.trim();
        if !vocab.is_empty() {
            cmd.arg("--prompt").arg(vocab);
        }
        // whisper-server has no -ng flag; hiding all Vulkan devices via an
        // invalid index forces the CPU backend (verified: "0 devices" + CPU
        // fallback, harmless warning on stderr).
        if !use_gpu {
            cmd.env("GGML_VK_VISIBLE_DEVICES", "-1");
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd.spawn().map_err(|e| e.to_string())?;
        if let Err(e) = crate::system::job::adopt(&child) {
            crate::logging::log_info("job", &format!("Warning: failed to adopt whisper-server: {}", e));
        }
        self.child = Some(child);
        self.key = Some(key.to_string());
        self.ready = false;
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.key = None;
        self.ready = false;
    }
}

/// whisper-server binds its socket only AFTER the model has loaded, so any
/// HTTP response at all (even 404) means it is ready for /inference.
/// `alive` is asked on every try: a process that already quit can never
/// answer, and waiting out the timeout cost a 120 s dictation.
pub async fn wait_ready(timeout: Duration, alive: impl Fn() -> Result<(), String>) -> Result<(), String> {
    wait_ready_at(WHISPER_PORT, timeout, alive).await
}

async fn wait_ready_at(port: u16, timeout: Duration, alive: impl Fn() -> Result<(), String>) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{port}/");
    let client = reqwest::Client::new();
    let start = Instant::now();
    loop {
        if client.get(&url).send().await.is_ok() {
            return Ok(());
        }
        alive()?;
        if start.elapsed() > timeout {
            return Err("whisper-server did not become ready in time".into());
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// POST the WAV to /inference and return the transcribed text.
pub async fn transcribe(audio_path: &Path) -> Result<String, String> {
    let bytes = tokio::fs::read(audio_path).await.map_err(|e| e.to_string())?;
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(|e| e.to_string())?;
    let form = reqwest::multipart::Form::new()
        .part("file", part)
        .text("response_format", "json");
    let resp = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{WHISPER_PORT}/inference"))
        .multipart(form)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("whisper-server inference failed: {}", resp.status()));
    }
    #[derive(serde::Deserialize)]
    struct Inference {
        text: String,
    }
    let out: Inference = resp.json().await.map_err(|e| e.to_string())?;
    Ok(out.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    // A whisper-server that crashed while loading never answers. The wait
    // used to run its full 120 s before dictation fell back to the CLI.
    #[tokio::test]
    async fn a_server_that_quit_ends_the_wait_at_once() {
        let quits = if cfg!(windows) {
            Command::new("cmd").args(["/c", "exit 3"]).spawn()
        } else {
            Command::new("sh").args(["-c", "exit 3"]).spawn()
        };
        let server = Mutex::new(WhisperServer { child: Some(quits.unwrap()), key: Some("k".into()), ready: false });
        let start = Instant::now();
        let res = wait_ready_at(free_port(), Duration::from_secs(120), || server.lock().unwrap().check_alive()).await;
        let err = res.expect_err("nothing will ever answer");
        assert!(start.elapsed() < Duration::from_secs(5), "waited {:?}", start.elapsed());
        assert!(err.contains("quit"), "{err}");
        assert!(!server.lock().unwrap().is_running("k"), "a quit server is not reused");
    }
}
