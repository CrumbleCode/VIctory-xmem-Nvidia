//! Check the upscaler chain without the title: Streamline's own report,
//! the handed-over device, DLSS's readiness, and three seconds of presents
//! with depth and motion vectors tagged (`--present`).
//!
//! `run.sh upscaler-check` runs this. It exits 1 when any printed line
//! reports a broken chain: "did not load", "NOT supported",
//! "no host D3D12 device", "failed" or "needs".

use anyhow::{bail, Result};

pub fn run(output: &Option<String>, device: bool, present: bool) -> Result<()> {
    let text = output
        .clone()
        .or_else(|| std::env::var("VICTORY_OUTPUT").ok())
        .unwrap_or_else(|| "2560x1440".to_owned());
    let Some((w, h)) = text
        .split_once(['x', 'X'])
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
    else {
        bail!("cannot read {text} as WIDTHxHEIGHT, e.g. --output 2560x1440");
    };
    let lines = victory_hle::streamline::check([w, h], device, present);
    for line in &lines {
        println!("{line}");
    }
    let broken = [
        "did not load",
        "NOT supported",
        "no host D3D12 device",
        "failed",
        "needs",
    ]
    .iter()
    .any(|marker| lines.iter().any(|line| line.contains(marker)));
    if broken {
        std::process::exit(1);
    }
    Ok(())
}
