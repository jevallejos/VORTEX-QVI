use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::domain::error::QviError;
use crate::domain::types::TapeEvent;

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
const SHA256_IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];
const HEX: &[u8; 16] = b"0123456789abcdef";

/// Episode-level manifest emitted alongside each recorded tape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpisodeManifest {
    pub schema_version: u8,
    pub episode_id: String,
    pub cluster_hour_utc: String,
    pub t_settle_ms: i64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub tape_file: String,
    pub sha256: String,
    pub event_count: u64,
    pub max_clock_skew_ms: i64,
    pub symbols: Vec<SymbolManifest>,
}

/// Per-symbol manifest metadata within an episode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolManifest {
    pub symbol: String,
    pub funding_interval_hours: u32,
    pub predicted_fr: f64,
    pub predicted_fr_e8: i64,
    pub settled_fr: Option<f64>,
    pub settled_fr_e8: Option<i64>,
    pub mark_price_settle_e8: Option<i64>,
    pub is_control: bool,
    pub is_anchor_btc: bool,
    pub l2_corrupted: bool,
    pub l2_gap_count: u64,
    pub has_binance_oracle: bool,
}

fn sha256_compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut w = [0u32; 64];
    for (dst, ch) in w[..16].iter_mut().zip(block.chunks_exact(4)) {
        *dst = u32::from_be_bytes([ch[0], ch[1], ch[2], ch[3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add((e & f) ^ ((!e) & g))
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (dst, add) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *dst = dst.wrapping_add(add);
    }
}

/// Computes lowercase hex SHA-256 of a file using O(1) 64 KiB streaming RAM.
pub fn sha256_file_hex(path: &Path) -> Result<String, QviError> {
    let mut file = File::open(path)?;
    let (mut state, mut blk, mut blen, mut total, mut io_buf) =
        (SHA256_IV, [0u8; 64], 0_usize, 0_u64, [0u8; 65_536]);
    loop {
        let n = file.read(&mut io_buf)?;
        if n == 0 {
            break;
        }
        total = total.wrapping_add(n as u64);
        sha256_feed(&mut state, &mut blk, &mut blen, &io_buf[..n]);
    }
    let mut pad = [0u8; 64];
    pad[0] = 0x80;
    let rem = (56_isize - blen as isize).rem_euclid(64) as usize;
    sha256_feed(
        &mut state,
        &mut blk,
        &mut blen,
        &pad[..if rem == 0 { 64 } else { rem }],
    );
    sha256_feed(
        &mut state,
        &mut blk,
        &mut blen,
        &total.wrapping_mul(8).to_be_bytes(),
    );
    Ok(state
        .iter()
        .flat_map(|w| w.to_be_bytes())
        .flat_map(|b| {
            [
                char::from(HEX[(b >> 4) as usize]),
                char::from(HEX[(b & 0xf) as usize]),
            ]
        })
        .collect())
}

fn sha256_feed(state: &mut [u32; 8], blk: &mut [u8; 64], blen: &mut usize, mut data: &[u8]) {
    while !data.is_empty() {
        let take = (64 - *blen).min(data.len());
        blk[*blen..*blen + take].copy_from_slice(&data[..take]);
        *blen += take;
        data = &data[take..];
        if *blen == 64 {
            sha256_compress(state, blk);
            *blen = 0;
        }
    }
}

/// Loads and validates `manifest.json` inside `episode_dir`.
pub fn load_manifest(episode_dir: &Path) -> Result<EpisodeManifest, QviError> {
    let m: EpisodeManifest = serde_json::from_reader(BufReader::new(File::open(
        episode_dir.join("manifest.json"),
    )?))?;
    if m.schema_version != 1 {
        return Err(QviError::UnsupportedSchemaVersion(m.schema_version));
    }
    let tp = Path::new(&m.tape_file);
    let bad_path = tp.is_absolute()
        || tp
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
    for (bad, field) in [
        (m.episode_id.trim().is_empty(), "episode_id"),
        (m.tape_file.trim().is_empty() || bad_path, "tape_file"),
        (m.sha256.trim().is_empty(), "sha256"),
        (m.window_end_ms < m.window_start_ms, "window"),
        (m.symbols.is_empty(), "symbols"),
    ] {
        if bad {
            return Err(QviError::MissingManifestField(field.to_owned()));
        }
    }
    Ok(m)
}

/// Verifies the recorded tape file matches the manifest SHA-256 digest.
pub fn verify_tape_sha256(episode_dir: &Path, manifest: &EpisodeManifest) -> Result<(), QviError> {
    let actual = sha256_file_hex(&episode_dir.join(&manifest.tape_file))?;
    let expected = manifest.sha256.to_ascii_lowercase();
    if actual != expected {
        return Err(QviError::Sha256Mismatch { expected, actual });
    }
    Ok(())
}

/// O(1)-RAM streaming JSONL v1 tape reader supporting plain `.jsonl` and `.jsonl.gz`.
pub struct TapeStreamReader {
    reader: BufReader<Box<dyn Read>>,
    child: Option<Child>,
    line_buf: String,
    prev_recv_ns: Option<i64>,
    events_read: u64,
}

impl TapeStreamReader {
    /// Opens a `.jsonl` or `.jsonl.gz` tape for monotonic streaming.
    pub fn open(path: &Path) -> Result<Self, QviError> {
        if !path.exists() {
            return Err(QviError::Io(std::io::Error::new(
                ErrorKind::NotFound,
                format!("missing: {}", path.display()),
            )));
        }
        let is_gz = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("gz"));
        let (stream, child): (Box<dyn Read>, Option<Child>) = if !is_gz {
            (Box::new(File::open(path)?), None)
        } else {
            let mut ch = spawn_gzip_stream(path)?;
            let out = ch
                .stdout
                .take()
                .ok_or_else(|| QviError::TapeDecompression("missing stdout".to_owned()))?;
            (Box::new(out), Some(ch))
        };
        Ok(Self {
            reader: BufReader::new(stream),
            child,
            line_buf: String::with_capacity(4096),
            prev_recv_ns: None,
            events_read: 0,
        })
    }

    pub fn events_read(&self) -> u64 {
        self.events_read
    }

    /// Reads and validates the next event in strictly non-decreasing `recv_ns` order.
    pub fn next_event(&mut self) -> Result<Option<TapeEvent>, QviError> {
        loop {
            self.line_buf.clear();
            if self.reader.read_line(&mut self.line_buf)? == 0 {
                if let Some(mut ch) = self.child.take() {
                    let st = ch.wait()?;
                    if !st.success() {
                        let mut msg = String::new();
                        if let Some(mut e) = ch.stderr.take() {
                            let _ = e.read_to_string(&mut msg);
                        }
                        return Err(QviError::TapeDecompression(format!(
                            "exit {st}: {}",
                            msg.trim()
                        )));
                    }
                }
                return Ok(None);
            }
            let trimmed = self.line_buf.trim();
            if trimmed.is_empty() {
                continue;
            }
            let ev: TapeEvent = serde_json::from_str(trimmed)?;
            if ev.v != 1 {
                return Err(QviError::UnsupportedSchemaVersion(ev.v));
            }
            if let Some(prev) = self.prev_recv_ns.filter(|&p| ev.recv_ns < p) {
                return Err(QviError::NonMonotonicTimestamp {
                    prev_ns: prev,
                    got_ns: ev.recv_ns,
                });
            }
            self.prev_recv_ns = Some(ev.recv_ns);
            self.events_read = self.events_read.saturating_add(1);
            return Ok(Some(ev));
        }
    }
}

impl Drop for TapeStreamReader {
    fn drop(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
    }
}

fn spawn_gzip_stream(path: &Path) -> Result<Child, QviError> {
    if let Ok(ch) = Command::new("gzip")
        .arg("-dc")
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        return Ok(ch);
    }
    let py =
        "import gzip,sys,shutil; shutil.copyfileobj(gzip.open(sys.argv[1],'rb'),sys.stdout.buffer)";
    for bin in ["python", "python3"] {
        if let Ok(ch) = Command::new(bin)
            .args(["-c", py])
            .arg(path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            return Ok(ch);
        }
    }
    Err(QviError::TapeDecompression(
        "no gzip/python decompressor available".to_owned(),
    ))
}
