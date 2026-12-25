# tunnipilet

[![crates.io](https://img.shields.io/crates/v/tunnipilet.svg)](https://crates.io/crates/tunnipilet)
[![docs.rs](https://docs.rs/tunnipilet/badge.svg)](https://docs.rs/tunnipilet)
[![License](https://img.shields.io/badge/license-Unlicense-blue.svg)](LICENSE)

A Rust client for Tallinn's public transport feeds. It provides strongly typed access to live vehicle positions, stop and departure data, and the city's static GTFS schedule.

## Features

- Live vehicle positions from `gps.txt`
- Stop list and SIRI stop identifiers
- Live departures for one or more stops
- Static GTFS schedule parsing
- Typed errors and feed parser functions for cached or test data

## Installation

```bash
cargo add tunnipilet
```

The client is asynchronous and uses `tokio`:

```bash
cargo add tokio --features macros,rt-multi-thread
```

## Quick start

```rust
use tunnipilet::Client;

#[tokio::main]
async fn main() -> Result<(), tunnipilet::Error> {
    let client = Client::new();

    let vehicles = client.vehicles().await?;
    println!("{} live vehicle positions", vehicles.len());

    let stops = client.stops().await?;
    let siri_id = stops
        .iter()
        .find_map(|stop| stop.siri_id.as_deref())
        .expect("the stop feed should contain a SIRI stop ID");

    let departures = client.departures(siri_id).await?;
    println!("{} upcoming departures", departures.departures.len());

    let gtfs = client.gtfs().await?;
    println!("{} GTFS stops", gtfs.stops.len());

    Ok(())
}
```

## Multiple stops

Pass comma-separated SIRI stop IDs to fetch departures for more than one stop:

```rust
let departures = client.departures("12230,12231").await?;

for departure in departures.departures {
    println!(
        "{:?} {} -> {} ({} seconds)",
        departure.vehicle_type,
        departure.line,
        departure.destination,
        departure.seconds_until_departure,
    );
}
```

Use `Stop::siri_id` to obtain the identifiers accepted by `departures`. It is separate from the stop's regular `Stop::id` and may be absent for stop groups.

## Terminal dashboard example

<img width="2112" height="1620" alt="image" src="https://github.com/user-attachments/assets/b0874c12-7c97-4ad4-981b-6f85da25eefa" />

Run the colourful interactive Ratatui example in a terminal:

```bash
cargo run --example tallinn
# Optionally sort stops by distance from your WGS84 coordinates:
cargo run --example tallinn -- --location 59.437 24.7536
```

Press `/` to search by stop name or ID, use the arrow keys to select a stop,
and press `b` or Enter for a full-screen departure board. Press `g` to browse
and search the static GTFS route catalogue; its entries do not imply that a
service is running now. `r` refreshes and `q` quits. Vehicle positions refresh every 10 seconds (manual refresh is limited
to once every five seconds); departures refresh every 15 seconds. The displayed
departure times are snapshots from the feed, not a continuously updated clock.

The nearby-vehicle panel shows straight-line distances to the selected stop,
not distances along a route. Vehicles are **not** matched to departures: the
feeds do not provide a reliable trip identifier for that association. GTFS is
downloaded separately and its route catalogue and schedule totals are shown. Location
is optional and supplied explicitly; the example does not access device GPS.
Feed failures are shown in the dashboard and the last successful snapshot is
retained where possible.

## Parsing cached feeds

The public parser functions are useful for fixtures or independently downloaded feed data:

```rust
let vehicles = tunnipilet::parse_vehicles(gps_text)?;
let stops = tunnipilet::parse_stops(stops_text)?;
let departures = tunnipilet::parse_departures(departures_text)?;
```

These functions return `tunnipilet::Error` and validate the feed structure they receive.

## Custom endpoints

To use a mirror or local test server, provide a base URL ending in `/`:

```rust
let url = "http://127.0.0.1:8080/".parse().unwrap();
let client = tunnipilet::Client::with_base_url(reqwest::Client::new(), url);
```

## Data notes

- Feed times are local seconds after midnight in `Europe/Tallinn`, not Unix timestamps.
- The departures feed can report time values beyond 24 hours.
- Vehicle positions are normally updated every five seconds. Avoid polling more frequently.
- The GPS dataset is published under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) by the publisher. Check the applicable terms for the data you use.
- The departures endpoint's optional undocumented `time` parameter is not exposed.

## Development

```bash
cargo test
cargo test -- --ignored  # requires live access to Tallinn's services
cargo clippy --all-targets --all-features
```

## License

This project is released under [The Unlicense](LICENSE).
