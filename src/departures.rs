use crate::{Error, VehicleType, feed_error};

/// Response to a departures request, including the feed's local clock and version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Departures {
    /// Server clock in seconds since midnight in Europe/Tallinn.
    pub current_time_seconds: u32,
    pub version: String,
    pub departures: Vec<Departure>,
}

/// One departure from a SIRI stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Departure {
    pub stop_id: String,
    pub vehicle_type: VehicleType,
    pub line: String,
    /// Feed time in seconds since local midnight, potentially beyond 24 hours.
    pub expected_time_seconds: Option<i32>,
    /// Feed time in seconds since local midnight, potentially beyond 24 hours.
    pub scheduled_time_seconds: Option<i32>,
    pub destination: String,
    /// Relative departure time in seconds, as supplied by the feed.
    pub seconds_until_departure: i32,
    /// Raw accessibility flag; `Z` denotes a low-floor vehicle.
    pub accessibility: Option<String>,
}

/// Parses the departures response, including empty and multiple-stop responses.
pub fn parse_departures(text: &str) -> Result<Departures, Error> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut records = reader.records();
    let header = records
        .next()
        .ok_or_else(|| feed_error("departures", "missing header"))?
        .map_err(|e| feed_error("departures", e))?;
    if header.len() != 6
        || header.get(0) != Some("Transport")
        || header.get(1) != Some("RouteNum")
        || header.get(2) != Some("ExpectedTimeInSeconds")
        || header.get(3) != Some("ScheduleTimeInSeconds")
    {
        return Err(feed_error("departures", "unexpected header"));
    }
    let mut response = Departures {
        current_time_seconds: header[4].parse().map_err(|e| feed_error("departures", e))?,
        version: header[5].to_owned(),
        departures: Vec::new(),
    };
    let mut stop_id: Option<String> = None;
    for record in records {
        let record = record.map_err(|e| feed_error("departures", e))?;
        if record.get(0) == Some("stop") {
            if record.len() != 2 || record[1].is_empty() {
                return Err(feed_error("departures", "invalid stop record"));
            }
            stop_id = Some(record[1].to_owned());
            continue;
        }
        if !(6..=7).contains(&record.len()) {
            return Err(feed_error("departures", "invalid departure record"));
        }
        let optional_time = |i: usize| -> Result<Option<i32>, Error> {
            if record[i].is_empty() {
                Ok(None)
            } else {
                Ok(Some(
                    record[i].parse().map_err(|e| feed_error("departures", e))?,
                ))
            }
        };
        response.departures.push(Departure {
            stop_id: stop_id
                .clone()
                .ok_or_else(|| feed_error("departures", "departure before stop"))?,
            vehicle_type: VehicleType::from_departure(&record[0]),
            line: record[1].to_owned(),
            expected_time_seconds: optional_time(2)?,
            scheduled_time_seconds: optional_time(3)?,
            destination: record[4].to_owned(),
            seconds_until_departure: record[5].parse().map_err(|e| feed_error("departures", e))?,
            accessibility: record.get(6).map(str::to_owned),
        });
    }
    Ok(response)
}
