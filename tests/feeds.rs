use tunnipilet::{VehicleType, parse_departures, parse_stops, parse_vehicles};

#[test]
fn gps_positions_preserve_coordinates_flags_and_unknown_modes() {
    let rows = parse_vehicles(
        "3,T6,24665130,59462700,,999,110,Z,140,Kopli\n\
         42,15,24746160,59419210,12,4,523,false,1,Vana-Lõuna\n",
    )
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].vehicle_type, VehicleType::Tram);
    assert_eq!(rows[0].longitude, 24.66513);
    assert_eq!(rows[0].latitude, 59.4627);
    assert_eq!(rows[0].bearing_degrees, None);
    assert_eq!(rows[0].speed_kmh, None);
    assert_eq!(rows[0].accessibility, "Z");
    assert_eq!(rows[1].vehicle_type, VehicleType::Other("42".into()));
    assert_eq!(rows[1].speed_kmh, Some(12));
    assert_eq!(rows[1].bearing_degrees, Some(4));
    assert!(parse_vehicles("3,T6,not-a-coordinate,59462700,,0,110,Z,140,Kopli").is_err());
    assert!(parse_vehicles("3,T6,1").is_err());
}

#[test]
fn departures_support_empty_and_multiple_stops() {
    let header =
        "Transport,RouteNum,ExpectedTimeInSeconds,ScheduleTimeInSeconds,12028,version20201024\n";
    let empty = parse_departures(header).unwrap();
    assert_eq!(empty.current_time_seconds, 12028);
    assert!(empty.departures.is_empty());
    let text = format!(
        "{header}stop,12230\nbus,27,44542,44542,Laagri alevik,370,Z\n\
         stop,12231\ntram,4,,90000,\"Station, terminal\",-10,false\n"
    );
    let response = parse_departures(&text).unwrap();
    assert_eq!(response.departures.len(), 2);
    assert_eq!(response.departures[0].stop_id, "12230");
    assert_eq!(response.departures[0].vehicle_type, VehicleType::Bus);
    assert_eq!(response.departures[0].expected_time_seconds, Some(44542));
    assert_eq!(response.departures[1].stop_id, "12231");
    assert_eq!(response.departures[1].expected_time_seconds, None);
    assert_eq!(response.departures[1].scheduled_time_seconds, Some(90000));
    assert_eq!(response.departures[1].destination, "Station, terminal");
    assert!(parse_departures(&format!("{header}bus,27,1,1,dest,0,Z\n")).is_err());
    assert!(parse_departures("not a feed").is_err());
}

#[test]
fn stops_inherit_names_and_keep_separate_siri_ids() {
    let stops = parse_stops(
        "\u{feff}ID;SiriID;Lat;Lng;Stops;Name;Info\n\
         a1;;5941622;2479887;1,2;Airport;0\n\
         1;12230;5941623;2479888;2\n\
         3;123;0;0\n",
    )
    .unwrap();
    assert_eq!(stops[0].siri_id, None);
    assert_eq!(stops[1].siri_id.as_deref(), Some("12230"));
    assert_eq!(stops[1].name, "Airport");
    assert_eq!(stops[1].related_stop_ids, ["2"]);
    assert_eq!(stops[0].latitude, Some(59.41622));
    assert_eq!(stops[2].latitude, None);
    assert!(stops[2].related_stop_ids.is_empty());
    assert!(parse_stops("ID;SiriID;Lat;Lng;Stops;Name\n1;2;x;3;;name").is_err());
}
