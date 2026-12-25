use crate::{Error, feed_error};

/// A stop or stop group in the city's stop list.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    /// Identifier used by the city's routes and stop list.
    pub id: String,
    /// Identifier for live departures, absent for stop groups.
    pub siri_id: Option<String>,
    /// Latitude in WGS84 degrees, absent when the feed reports zero.
    pub latitude: Option<f64>,
    /// Longitude in WGS84 degrees, absent when the feed reports zero.
    pub longitude: Option<f64>,
    /// Related stop IDs, as supplied by the feed.
    pub related_stop_ids: Vec<String>,
    /// Name, inherited from the preceding row when omitted by the feed.
    pub name: String,
}

/// Parses the city's semicolon-separated stop list.
pub fn parse_stops(text: &str) -> Result<Vec<Stop>, Error> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .has_headers(false)
        .flexible(true)
        .from_reader(text.trim_start_matches('\u{feff}').as_bytes());
    let mut records = reader.records();
    let header = records
        .next()
        .ok_or_else(|| feed_error("stops", "missing header"))?
        .map_err(|e| feed_error("stops", e))?;
    if header
        .iter()
        .take(6)
        .ne(["ID", "SiriID", "Lat", "Lng", "Stops", "Name"])
    {
        return Err(feed_error("stops", "unexpected header"));
    }
    let mut name = String::new();
    let mut stops = Vec::new();
    for record in records {
        let record = record.map_err(|e| feed_error("stops", e))?;
        if record.len() < 4 || record[0].is_empty() {
            return Err(feed_error("stops", "invalid stop record"));
        }
        if let Some(new_name) = record.get(5).filter(|value| !value.is_empty()) {
            name = new_name.to_owned();
        }
        if name.is_empty() {
            return Err(feed_error("stops", "stop has no name to inherit"));
        }
        let coordinate = |index: usize| -> Result<Option<f64>, Error> {
            let value: i32 = record[index].parse().map_err(|e| feed_error("stops", e))?;
            Ok((value != 0).then_some(f64::from(value) / 100_000.0))
        };
        stops.push(Stop {
            id: record[0].to_owned(),
            siri_id: (!record[1].is_empty()).then(|| record[1].to_owned()),
            latitude: coordinate(2)?,
            longitude: coordinate(3)?,
            related_stop_ids: record
                .get(4)
                .unwrap_or_default()
                .split(',')
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect(),
            name: name.clone(),
        });
    }
    Ok(stops)
}
