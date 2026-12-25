//! An asynchronous client for Tallinn's public transport feeds.
//!
//! ```no_run
//! # async fn example() -> Result<(), tunnipilet::Error> {
//! let client = tunnipilet::Client::new();
//! let positions = client.vehicles().await?;
//! let stops = client.stops().await?;
//! if let Some(id) = stops.iter().find_map(|stop| stop.siri_id.as_deref()) {
//!     let departures = client.departures(id).await?;
//!     println!("{} upcoming departures", departures.departures.len());
//! }
//! let schedule = client.gtfs().await?;
//! println!("{} vehicles, {} GTFS stops", positions.len(), schedule.stops.len());
//! # Ok(())
//! # }
//! ```
//!
//! The stop IDs used for departures are SIRI IDs, not necessarily GTFS IDs.
//! The departures endpoint's optional `time` parameter is undocumented and
//! intentionally omitted. Feed times are local seconds after midnight in
//! Europe/Tallinn, not Unix timestamps. Positions are normally updated every
//! five seconds; avoid polling more often. The GPS dataset is published under
//! CC BY 4.0; check the publisher's terms for all data before use.

mod departures;
mod stops;
mod vehicles;

pub use departures::{Departure, Departures, parse_departures};
pub use gtfs_structures;
pub use stops::{Stop, parse_stops};
pub use vehicles::{Vehicle, VehicleType, parse_vehicles};

use std::io::Cursor;

/// Errors returned by the client and feed parsers.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// An HTTP request failed or returned an unsuccessful status.
    #[error("transport request failed: {0}")]
    Http(#[from] reqwest::Error),
    /// The configured base URL cannot be used to construct an endpoint URL.
    #[error("invalid base URL: {0}")]
    Url(#[from] url::ParseError),
    /// A feed was malformed.
    #[error("invalid {feed} feed: {message}")]
    Feed {
        /// Feed name.
        feed: &'static str,
        /// Description of the malformed record.
        message: String,
    },
    /// The GTFS archive could not be parsed.
    #[error("invalid GTFS archive: {0}")]
    Gtfs(#[from] gtfs_structures::Error),
    /// The GTFS parsing task failed.
    #[error("GTFS parsing task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// HTTP client for the published Tallinn transport feeds.
#[derive(Clone, Debug)]
pub struct Client {
    http: reqwest::Client,
    base_url: reqwest::Url,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    /// Creates a client using the official service.
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent(concat!("tunnipilet/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("the default HTTP client is valid"),
            base_url: reqwest::Url::parse("https://transport.tallinn.ee/")
                .expect("the built-in URL is valid"),
        }
    }

    /// Uses a caller-configured HTTP client and service base URL.
    ///
    /// The URL must end in `/`; endpoint paths are resolved relative to it.
    pub fn with_base_url(http: reqwest::Client, base_url: reqwest::Url) -> Self {
        Self { http, base_url }
    }

    /// Fetches the latest vehicle positions.
    pub async fn vehicles(&self) -> Result<Vec<Vehicle>, Error> {
        let text = self
            .http
            .get(self.base_url.join("gps.txt")?)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        parse_vehicles(&text)
    }

    /// Fetches live departures for one or more comma-separated SIRI stop IDs.
    pub async fn departures(&self, stop_ids: &str) -> Result<Departures, Error> {
        let text = self
            .http
            .get(self.base_url.join("siri-stop-departures.php")?)
            .query(&[("stopid", stop_ids)])
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        parse_departures(&text)
    }

    /// Fetches the stop list, including the SIRI IDs used by the departures feed.
    pub async fn stops(&self) -> Result<Vec<Stop>, Error> {
        let text = self
            .http
            .get(self.base_url.join("data/stops.txt")?)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        parse_stops(&text)
    }

    /// Downloads and parses the static GTFS schedule on a blocking worker.
    pub async fn gtfs(&self) -> Result<gtfs_structures::Gtfs, Error> {
        let bytes = self
            .http
            .get(self.base_url.join("data/gtfs.zip")?)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        Ok(tokio::task::spawn_blocking(move || {
            gtfs_structures::Gtfs::from_reader(Cursor::new(bytes))
        })
        .await??)
    }
}

fn feed_error(feed: &'static str, message: impl std::fmt::Display) -> Error {
    Error::Feed {
        feed,
        message: message.to_string(),
    }
}
