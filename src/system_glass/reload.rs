//! Reload the current configuration on the glass worker. If IPC is unavailable,
//! the validated include is still in place for Niri's normal file watcher.
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

pub(super) fn current(socket: &Path) -> Option<bool> {
    reload_with(|| {
        // Don't block shutdown on a full listener queue.
        let fd = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        connect(&fd, &SocketAddrUnix::new(socket)?)?;
        Ok(UnixStream::from(fd))
    })
}

// Bound the entire read, even if a partial event arrives one byte at a time.
struct Events {
    socket: UnixStream,
    deadline: Instant,
}

impl Read for Events {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.socket.set_read_timeout(Some(remaining))?;
        self.socket.read(buf)
    }
}

fn config_loaded(events: &mut BufReader<Events>) -> Option<bool> {
    let mut line = Vec::new();
    loop {
        line.clear();
        // Ignore the subscription reply and unrelated state, including windows.
        events
            .by_ref()
            .take(1024 * 1024)
            .read_until(b'\n', &mut line)
            .ok()?;
        if line.last() != Some(&b'\n') {
            return None;
        }
        if line.starts_with(b"{\"ConfigLoaded\"") {
            let event: serde_json::Value = serde_json::from_slice(&line).ok()?;
            return Some(!event["ConfigLoaded"]["failed"].as_bool()?);
        }
    }
}

fn reload_with(mut open: impl FnMut() -> io::Result<UnixStream>) -> Option<bool> {
    let events = open().ok().and_then(|mut socket| {
        socket.write_all(b"\"EventStream\"\n").ok()?;
        socket.set_nonblocking(false).ok()?;
        let mut events = BufReader::new(Events {
            socket,
            deadline: Instant::now() + Duration::from_millis(100),
        });
        // The first ConfigLoaded describes the previous load, even if it failed.
        config_loaded(&mut events)?;
        Some(events)
    });

    // The action's reply only acknowledges queuing. Keep the connection open
    // and wait for the real event, including a possible watcher-driven reload.
    let mut action = open().ok()?;
    action
        .write_all(b"{\"Action\":{\"LoadConfigFile\":{\"path\":null}}}\n")
        .ok()?;
    let mut events = events?;
    events.get_mut().deadline = Instant::now() + Duration::from_millis(550);
    config_loaded(&mut events)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_load_confirms_the_current_profile() {
        for failed in [false, true] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let (action, mut reply) = UnixStream::pair().unwrap();
            writeln!(server, r#"{{"Ok":"Handled"}}"#).unwrap();
            writeln!(server, r#"{{"ConfigLoaded":{{"failed":{}}}}}"#, !failed).unwrap();
            let mut first = true;
            let loaded = reload_with(|| {
                if std::mem::take(&mut first) {
                    return client.try_clone();
                }
                let mut subscription = String::new();
                BufReader::new(&mut server).read_line(&mut subscription)?;
                assert_eq!(subscription, "\"EventStream\"\n");
                writeln!(
                    server,
                    r#"{{"OverviewOpenedOrClosed":{{"is_open":false}}}}"#
                )?;
                writeln!(server, r#"{{"ConfigLoaded":{{"failed":{failed}}}}}"#)?;
                action.try_clone()
            });
            assert_eq!(loaded, Some(!failed));
            let mut command = String::new();
            BufReader::new(&mut reply).read_line(&mut command).unwrap();
            assert_eq!(
                command,
                "{\"Action\":{\"LoadConfigFile\":{\"path\":null}}}\n"
            );
        }
    }

    #[test]
    fn disconnected_or_incomplete_events_do_not_confirm_a_reload() {
        assert_eq!(reload_with(|| Err(io::ErrorKind::NotFound.into())), None);
        let (socket, mut server) = UnixStream::pair().unwrap();
        server
            .write_all(b"{\"ConfigLoaded\":{\"failed\":false}")
            .unwrap();
        let mut events = BufReader::new(Events {
            socket,
            deadline: Instant::now() + Duration::from_millis(10),
        });
        assert_eq!(config_loaded(&mut events), None);
    }
}
