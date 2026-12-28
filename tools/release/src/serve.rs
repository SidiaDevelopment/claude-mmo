//! A small download server for trying releases on this PC, and for the
//! tests, which make it fail. Not for the internet.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// What a test makes of an answer before it is sent.
pub enum Answer {
    AsItIs,
    /// This status, and nothing else.
    Status(u16),
    /// Breaks off after so many bytes of the contents.
    CutAfter(usize),
    /// One byte of the contents is another one.
    Damaged,
    /// Everything, whatever part was asked for.
    Whole,
}

type Meddle = dyn Fn(&str) -> Answer + Send + Sync;

pub struct Server {
    pub address: SocketAddr,
    /// Bytes of contents that were sent, by path.
    sent: Arc<Mutex<Vec<(String, u64)>>>,
}

impl Server {
    /// Hands out a folder until the program ends.
    pub fn start(
        folder: &Path,
        port: u16,
        meddle: impl Fn(&str) -> Answer + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let address = listener.local_addr()?;
        let sent = Arc::new(Mutex::new(Vec::new()));
        let (folder, log) = (folder.to_owned(), sent.clone());
        let meddle: Arc<Meddle> = Arc::new(meddle);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (folder, meddle, log) = (folder.clone(), meddle.clone(), log.clone());
                std::thread::spawn(move || {
                    // A client that goes away is its own business.
                    let _ = converse(&stream, &folder, &*meddle, &log);
                });
            }
        });
        Ok(Self { address, sent })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Bytes of packs that were sent since this was last asked.
    pub fn sent(&self) -> u64 {
        let mut sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
        let packs = sent.iter().filter(|(path, _)| path.starts_with("/packs/"));
        let bytes = packs.map(|(_, bytes)| bytes).sum();
        sent.clear();
        bytes
    }
}

fn converse(
    stream: &TcpStream,
    folder: &Path,
    meddle: &Meddle,
    log: &Mutex<Vec<(String, u64)>>,
) -> std::io::Result<()> {
    stream.set_nodelay(true)?;
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
        let mut range = None;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header)?;
            let header = header.trim().to_lowercase();
            if header.is_empty() {
                break;
            }
            if let Some(asked) = header.strip_prefix("range: bytes=") {
                let (from, to) = asked.split_once('-').unwrap_or_default();
                range = from.parse::<u64>().ok().zip(to.parse::<u64>().ok());
            }
        }
        if !answer(stream, folder, &path, range, meddle(&path), log)? {
            return Ok(());
        }
    }
}

/// Answers one request. `false`: the connection is to be closed.
fn answer(
    mut to: &TcpStream,
    folder: &Path,
    path: &str,
    mut range: Option<(u64, u64)>,
    how: Answer,
    log: &Mutex<Vec<(String, u64)>>,
) -> std::io::Result<bool> {
    let status = |mut to: &TcpStream, status: u16| {
        write!(to, "HTTP/1.1 {status} No\r\nContent-Length: 0\r\n\r\n").map(|()| true)
    };
    if let Answer::Status(code) = how {
        return status(to, code);
    }
    if matches!(how, Answer::Whole) {
        range = None;
    }
    let mut at = PathBuf::from(folder);
    for part in path.split('/').filter(|part| !part.is_empty()) {
        if part.starts_with('.') || part.contains(['\\', ':']) {
            return status(to, 404);
        }
        at.push(part);
    }
    let Ok(mut file) = std::fs::File::open(&at) else {
        return status(to, 404);
    };
    let whole = file.metadata()?.len();
    let (from, bytes) = match range {
        Some((from, last)) if from <= last && last < whole => (from, last - from + 1),
        Some(_) => return status(to, 416),
        None => (0, whole),
    };
    let head = if range.is_some() {
        let last = from + bytes - 1;
        format!("206 Partial Content\r\nContent-Range: bytes {from}-{last}/{whole}")
    } else {
        "200 OK".to_owned()
    };
    write!(to, "HTTP/1.1 {head}\r\nContent-Length: {bytes}\r\n\r\n")?;
    file.seek(SeekFrom::Start(from))?;
    let mut left = match how {
        Answer::CutAfter(most) => bytes.min(most as u64),
        _ => bytes,
    };
    let cut = left < bytes;
    let mut damaged = matches!(how, Answer::Damaged);
    let mut sent = 0;
    let mut buffer = vec![0; 64 * 1024];
    let mut result = Ok(!cut);
    while left > 0 {
        let part = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..part])?;
        if std::mem::take(&mut damaged) {
            buffer[part / 2] ^= 1;
        }
        if let Err(e) = to.write_all(&buffer[..part]) {
            result = Err(e);
            break;
        }
        left -= part as u64;
        sent += part as u64;
    }
    let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
    log.push((path.to_owned(), sent));
    result
}
