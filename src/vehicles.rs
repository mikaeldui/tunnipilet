use crate::{Error, feed_error};

/// Vehicle mode. Unknown values are retained for forward compatibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VehicleType {
    Trolleybus,
    Bus,
    Tram,
    NightBus,
    Other(String),
}

impl VehicleType {
    pub(crate) fn from_gps(value: &str) -> Self {
        match value {
            "1" => Self::Trolleybus,
            "2" => Self::Bus,
            "3" => Self::Tram,
            "7" => Self::NightBus,
            other => Self::Other(other.to_owned()),
        }
    }

    pub(crate) fn from_departure(value: &str) -> Self {
        match value {
            "trol" => Self::Trolleybus,
            "bus" => Self::Bus,
            "tram" => Self::Tram,
            "nightbus" => Self::NightBus,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// A vehicle position from the GPS snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Vehicle {
    pub vehicle_type: VehicleType,
    pub line: String,
    /// Longitude in WGS84 degrees.
    pub longitude: f64,
    /// Latitude in WGS84 degrees.
    pub latitude: f64,
    /// Speed in km/h, when reported.
    pub speed_kmh: Option<u32>,
    /// Bearing in degrees clockwise from north; 999 means unavailable.
    pub bearing_degrees: Option<u16>,
    pub vehicle_number: String,
    /// Raw accessibility flag; `Z` denotes a low-floor vehicle.
    pub accessibility: String,
    /// An undocumented feed field, retained without interpretation.
    pub extra: String,
    pub destination: String,
}

/// Parses the headerless `gps.txt` snapshot.
pub fn parse_vehicles(text: &str) -> Result<Vec<Vehicle>, Error> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .from_reader(text.as_bytes());
    reader
        .records()
        .map(|record| {
            let record = record.map_err(|e| feed_error("GPS", e))?;
            if record.len() != 10 {
                return Err(feed_error(
                    "GPS",
                    format!("expected 10 fields, got {}", record.len()),
                ));
            }
            let number = |i: usize| -> Result<i32, Error> {
                record[i].parse().map_err(|e| feed_error("GPS", e))
            };
            let bearing: u16 = record[5].parse().map_err(|e| feed_error("GPS", e))?;
            Ok(Vehicle {
                vehicle_type: VehicleType::from_gps(&record[0]),
                line: record[1].to_owned(),
                longitude: f64::from(number(2)?) / 1_000_000.0,
                latitude: f64::from(number(3)?) / 1_000_000.0,
                speed_kmh: if record[4].is_empty() {
                    None
                } else {
                    Some(record[4].parse().map_err(|e| feed_error("GPS", e))?)
                },
                bearing_degrees: if bearing == 999 { None } else { Some(bearing) },
                vehicle_number: record[6].to_owned(),
                accessibility: record[7].to_owned(),
                extra: record[8].to_owned(),
                destination: record[9].to_owned(),
            })
        })
        .collect()
}
