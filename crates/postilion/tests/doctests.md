```no_run
async fn example() -> Result<(), Box<dyn std::error::Error>> {
use postilion::{Event, Radio, Station, StationConfig};
use retinue::identity::PrivateIdentity;

let identity = PrivateIdentity::from_secret_bytes(&[0x42; 64]);
let mut station = Station::open(StationConfig::new("COM6", "alice", identity))
.await?;

println!("you are {}", station.address());
while let Some(event) = station.next_event().await {
    if let Event::Message { from, payload, .. } = event {
        println!("[{from}] {}", String::from_utf8_lossy(&payload.content));
    }
}
Ok(()) }
```
