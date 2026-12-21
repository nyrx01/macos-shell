//! A page owns one helper process. Only the worker touches its pipes.
//! Each job wakes the Wayland poll independently, including on helper failure.
use serde::{Serialize, de::DeserializeOwned};
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write, pipe};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

struct Session {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Session {
    fn open(script: &str) -> Option<Self> {
        let mut child = Command::new("python3")
            .args(["-I", "-B", "-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let output = BufReader::new(child.stdout.take()?);
        Some(Self { child, output })
    }

    fn exchange<T: Serialize, R: DeserializeOwned>(&mut self, request: T) -> Option<R> {
        let input = self.child.stdin.as_mut()?;
        let mut line = serde_json::to_vec(&request).ok()?;
        drop(request);
        line.push(b'\n');
        input.write_all(&line).ok()?;
        drop(line);
        let mut response = String::new();
        self.output.read_line(&mut response).ok()?;
        serde_json::from_str(&response).ok()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) struct Job<R> {
    pub reply: Receiver<R>,
    pub ready: Option<PipeReader>,
}

struct Work<T, R> {
    request: T,
    reply: mpsc::Sender<R>,
    done: Option<PipeWriter>,
}

pub(super) struct Worker<T, R>(mpsc::Sender<Work<T, R>>);

impl<T: Serialize + Send + 'static, R: DeserializeOwned + Send + 'static> Worker<T, R> {
    pub fn with_helper(script: &'static str) -> Self {
        let (send, inbox) = mpsc::channel::<Work<T, R>>();
        let _ = std::thread::Builder::new()
            .name("settings-bridge".into())
            .spawn(move || {
                let mut session = None;
                while let Ok(work) = inbox.recv() {
                    if session.is_none() {
                        session = Session::open(script);
                    }
                    if let Some(reply) = session.as_mut().and_then(|s| s.exchange(work.request)) {
                        let _ = work.reply.send(reply);
                    } else {
                        // Reopen on the next request. Never replay a mutation on failure.
                        session = None;
                    }
                    drop(work.reply);
                    // Closing the write end wakes the Wayland poll after the reply is ready.
                    drop(work.done);
                }
            });
        Self(send)
    }

    pub fn send(&self, request: T) -> Job<R> {
        let (send, reply) = mpsc::channel();
        let (ready, done) = pipe().map(|(r, w)| (Some(r), Some(w))).unwrap_or_default();
        let _ = self.0.send(Work {
            request,
            reply: send,
            done,
        });
        Job { reply, ready }
    }
}
