//! A pretend Chromecast, for working on casting without a device:
//!
//! ```text
//! cargo run -p volt-server-core --features cast-simulator --example cast_simulator
//! VOLT_CAST_DEVICES="Test TV=127.0.0.1:8009" volt serve
//! ```

use std::time::Duration;

use volt_server_core::casting::simulator::Simulator;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let port = match std::env::args().nth(1) {
        Some(port) => port.parse()?,
        None => 8009,
    };
    let device = Simulator::start(([127, 0, 0, 1], port).into(), 1.0).await?;
    println!("Pretend Chromecast on {}", device.address);
    let mut shown = String::new();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now = device.snapshot();
        let title = now
            .loads
            .last()
            .and_then(|load| load["media"]["metadata"]["title"].as_str())
            .unwrap_or("nothing");
        let line = format!(
            "running={} {} {title} at {} s, volume {:.0}%{}, {} requests",
            now.running,
            now.player_state,
            now.position_ms / 1000,
            now.volume * 100.0,
            if now.muted { " (muted)" } else { "" },
            now.fetches.len(),
        );
        if line != shown {
            println!("{line}");
            shown = line;
        }
    }
}
