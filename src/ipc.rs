use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    time::Duration,
};

fn connect(request: &Value) -> io::Result<UnixStream> {
    let path = std::env::var_os("NIRI_SOCKET")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "NIRI_SOCKET is not set"))?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    serde_json::to_writer(&mut stream, request)?;
    stream.write_all(b"\n")?;
    Ok(stream)
}

fn response(reply: Value) -> io::Result<Value> {
    if let Some(error) = reply.get("Err") {
        return Err(io::Error::other(format!("niri: {error}")));
    }
    reply
        .get("Ok")
        .cloned()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid niri response"))
}

pub fn request(request: Value) -> io::Result<Value> {
    let mut reader = BufReader::new(connect(&request)?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    response(serde_json::from_str(&line)?)
}

pub struct EventStream {
    reader: BufReader<UnixStream>,
    pending: Vec<u8>,
    acknowledged: bool,
}

impl EventStream {
    pub fn connect() -> io::Result<Self> {
        let stream = connect(&Value::from("EventStream"))?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            reader: BufReader::new(stream),
            pending: Vec::new(),
            acknowledged: false,
        })
    }

    pub fn fd(&self) -> std::os::fd::RawFd {
        self.reader.get_ref().as_raw_fd()
    }

    // Keep partial lines across readiness notifications. A single notification
    // may also contain several events, including data buffered by BufReader.
    pub fn next_event(&mut self) -> io::Result<Option<Value>> {
        loop {
            match self.reader.read_until(b'\n', &mut self.pending) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "niri event stream disconnected",
                    ));
                }
                Ok(_) if self.pending.last() != Some(&b'\n') => continue,
                Ok(_) => {
                    let event = serde_json::from_slice(&self.pending)?;
                    self.pending.clear();
                    if self.acknowledged {
                        return Ok(Some(event));
                    }
                    if response(event)? != "Handled" {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "unexpected event stream response",
                        ));
                    }
                    self.acknowledged = true;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_handles_fragmented_and_batched_messages() {
        let (reader, mut writer) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let mut stream = EventStream {
            reader: BufReader::new(reader),
            pending: Vec::new(),
            acknowledged: false,
        };
        writer.write_all(b"{\"Ok\":\"Han").unwrap();
        assert!(stream.next_event().unwrap().is_none());
        writer
            .write_all(b"dled\"}\n{\"OverviewOpenedOrClosed\":{\"is_open\":tr")
            .unwrap();
        assert!(stream.next_event().unwrap().is_none());
        writer.write_all(b"ue}}\n{\"FutureEvent\":{}}\n").unwrap();
        assert_eq!(
            stream.next_event().unwrap().unwrap()["OverviewOpenedOrClosed"]["is_open"],
            true
        );
        assert!(
            stream
                .next_event()
                .unwrap()
                .unwrap()
                .get("FutureEvent")
                .is_some()
        );
        assert!(stream.next_event().unwrap().is_none());
        drop(writer);
        assert_eq!(
            stream.next_event().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn response_rejects_errors_and_missing_envelopes() {
        assert!(response(serde_json::json!({"Err": "denied"})).is_err());
        assert!(response(serde_json::json!({"Windows": []})).is_err());
        assert_eq!(
            response(serde_json::json!({"Ok": "Handled"})).unwrap(),
            "Handled"
        );
    }
}
