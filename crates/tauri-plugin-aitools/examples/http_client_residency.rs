//! Compare the production request-pool builders without opening a connection.

use std::io::{self, Write};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let clients: usize = std::env::args().nth(1).ok_or("supply 0 or 2")?.parse()?;
    if !matches!(clients, 0 | 2) {
        return Err("supply 0 or 2".into());
    }
    let mut pools = Vec::new();
    let start = std::time::Instant::now();
    for timeout in [60, 30].into_iter().take(clients) {
        pools.push(
            reqwest::Client::builder()
                .timeout(Duration::from_secs(timeout))
                .build()?,
        );
    }
    println!("ready {}", start.elapsed().as_micros());
    io::stdout().flush()?;
    std::thread::sleep(Duration::from_secs(5));
    drop(pools);
    Ok(())
}
