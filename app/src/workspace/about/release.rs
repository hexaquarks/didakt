use std::{io::Read, thread, time::Duration};

const LATEST: &str = "https://api.github.com/repos/hexaquarks/didakt/releases/latest";

#[derive(Default, Debug, PartialEq)]
pub(super) enum Status {
    #[default]
    Checking,
    Current,
    Available(String),
    Unavailable,
}

#[derive(Default)]
pub(in crate::workspace) struct Check {
    worker: Option<thread::JoinHandle<Status>>,
}

impl Check {
    pub(in crate::workspace) fn start(&mut self) {
        // Reopening About while a request is in flight shares that request.
        if self.worker.as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        self.worker = thread::Builder::new()
            .spawn(|| fetch(LATEST).unwrap_or(Status::Unavailable))
            .ok();
    }

    pub(super) fn poll(&mut self) -> Option<Status> {
        let Some(worker) = self.worker.as_ref() else {
            return Some(Status::Unavailable);
        };
        if !worker.is_finished() {
            return None;
        }

        let job = self.worker.take().expect("finished release check");
        Some(job.join().unwrap_or(Status::Unavailable))
    }
}

fn fetch(url: &str) -> Option<Status> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(concat!("Didakt/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(6));
    #[cfg(test)]
    let client = client.no_proxy();

    let client = client.build().ok()?;
    let response = client.get(url).send().ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    response.take(256 * 1024).read_to_end(&mut bytes).ok()?;
    compare(&bytes, env!("CARGO_PKG_VERSION"))
}

fn compare(bytes: &[u8], installed: &str) -> Option<Status> {
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
    }

    let release: Release = serde_json::from_slice(bytes).ok()?;
    let latest = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    if version(latest)? > version(installed)? {
        Some(Status::Available(format!("v{latest}")))
    } else {
        Some(Status::Current)
    }
}

fn version(value: &str) -> Option<[u32; 3]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_check_reads_a_stable_tag_and_rejects_http_errors() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        for (status, expected) in [("200 OK", Some(Status::Current)), ("403 Forbidden", None)] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let url = format!("http://{}/releases/latest", listener.local_addr().unwrap());
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = BufReader::new(&stream).lines();
                assert_eq!(
                    request.next().unwrap().unwrap(),
                    "GET /releases/latest HTTP/1.1"
                );
                for line in request {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }

                let body = format!(r#"{{"tag_name":"v{}"}}"#, env!("CARGO_PKG_VERSION"));
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            });

            assert_eq!(fetch(&url), expected);
            server.join().unwrap();
        }
    }

    #[test]
    fn reopening_during_a_check_shares_the_in_flight_result() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let job = thread::spawn(move || receiver.recv().unwrap());
        let mut check = Check { worker: Some(job) };
        check.start();
        assert_eq!(check.poll(), None);

        sender.send(Status::Current).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(status) = check.poll() {
                assert_eq!(status, Status::Current);
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
    }

    #[test]
    fn compares_stable_release_numbers_and_rejects_bad_responses() {
        let release = br#"{"tag_name":"v0.10.2"}"#;
        assert_eq!(
            compare(release, "0.9.9"),
            Some(Status::Available("v0.10.2".into()))
        );
        assert_eq!(compare(release, "0.10.2"), Some(Status::Current));
        assert_eq!(compare(release, "1.0.0"), Some(Status::Current));
        for tag in ["", "v1", "v1.2.3-beta", "v1.2.3.4", "v1.2.+3", "v1.2.3\n"] {
            let data = serde_json::json!({"tag_name": tag}).to_string();
            assert_eq!(compare(data.as_bytes(), "0.4.0"), None);
        }
        assert_eq!(compare(br#"{"message":"rate limited"}"#, "0.4.0"), None);
    }
}
