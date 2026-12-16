//! Offline MyPatterns transfer experiment. Does not open a socket or drive hardware.
//!
//!     cargo run --example mypatterns -- Flag.zhs > generated.hex
//!
//! One hex line per outgoing payload. Compare with MyPatterns Android 1.0.50
//! packet builders and the timer's final datagram handoff in the offline lab.
//! Only discovery, connection and file packets are modeled. Settings, page
//! transitions, existing machine data and monitoring are outside this trace.

use anyhow::{Context, Result, ensure};
use clap::Parser;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use zigzag::formats::read::read_stitch_file;

use zigzag::machine::mypatterns::{MAX_BYTES, accepts, transfer};

#[derive(Parser)]
struct Args {
    /// An existing HSING12 design. Uses its short ASCII filename in the header.
    design: PathBuf,
    /// Wait for simulated replies on stdin (one hex line, or "timeout").
    /// Without this option just print a first-attempt trace.
    #[arg(long)]
    exchange: bool,
}

fn exchange(request: &[u8], wait: bool) -> Result<bool> {
    let mut out = io::stdout().lock();
    for b in request {
        write!(out, "{b:02x}")?;
    }
    writeln!(out)?;
    if !wait {
        return Ok(true);
    }
    out.flush()?;
    let mut line = String::new();
    io::stdin().lock().take(1025).read_line(&mut line)?;
    ensure!(line.ends_with('\n'), "missing or oversized simulator reply");
    let line = line.trim_end();
    if line == "timeout" {
        return Ok(false);
    }
    ensure!(
        line.is_ascii() && line.len().is_multiple_of(2),
        "expected hex reply"
    );
    let bytes = (0..line.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&line[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        accepts(request, &bytes),
        "invalid or out-of-order acknowledgment"
    );
    Ok(true)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let name = args
        .design
        .file_name()
        .and_then(|s| s.to_str())
        .context("missing filename")?;
    let mut data = Vec::new();
    std::fs::File::open(&args.design)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_BYTES, "design exceeds 1 MiB lab limit");
    let design = read_stitch_file(&data, "zhs")?;
    for note in design.notes {
        eprintln!("{note}");
    }
    transfer(name, &data, |request| exchange(request, args.exchange))
}
