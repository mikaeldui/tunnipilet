use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tunnipilet::{Client, Error};

async fn server(status: &str, body: &str) -> (Client, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let status = status.to_owned();
    let body = body.to_owned();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 4096];
        let len = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..len].to_vec()).unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        request
    });
    let url = format!("http://{address}/").parse().unwrap();
    (Client::with_base_url(reqwest::Client::new(), url), task)
}

#[tokio::test]
async fn departures_request_uses_siri_ids_and_parses_empty_response() {
    let (client, request) = server(
        "200 OK",
        "Transport,RouteNum,ExpectedTimeInSeconds,ScheduleTimeInSeconds,12028,version20201024\n",
    )
    .await;
    assert!(
        client
            .departures("12230,12231")
            .await
            .unwrap()
            .departures
            .is_empty()
    );
    let request = request.await.unwrap();
    assert!(request.starts_with("GET /siri-stop-departures.php?stopid=12230%2C12231 "));
}

#[tokio::test]
async fn client_propagates_http_and_gtfs_errors() {
    let (client, request) = server("503 Service Unavailable", "unavailable").await;
    assert!(matches!(client.vehicles().await, Err(Error::Http(_))));
    assert!(request.await.unwrap().starts_with("GET /gps.txt "));

    let (client, request) = server("200 OK", "not a zip").await;
    assert!(matches!(client.gtfs().await, Err(Error::Gtfs(_))));
    assert!(request.await.unwrap().starts_with("GET /data/gtfs.zip "));
}

#[tokio::test]
#[ignore = "requires network access to Tallinn's services"]
async fn live_feeds_are_compatible() {
    let client = Client::new();
    assert!(!client.vehicles().await.unwrap().is_empty());
    let stops = client.stops().await.unwrap();
    let siri_id = stops
        .iter()
        .find_map(|stop| stop.siri_id.as_deref())
        .unwrap();
    client.departures(siri_id).await.unwrap();
    let gtfs = client.gtfs().await.unwrap();
    assert!(!gtfs.stops.is_empty());
    assert!(!gtfs.trips.is_empty());
}
