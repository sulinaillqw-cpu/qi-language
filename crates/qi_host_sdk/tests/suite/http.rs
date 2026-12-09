use qi_host_sdk::{
    services::http::{HttpClient, HttpConfig},
    OperationLimits,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn serve(response: &'static [u8], delay: Duration) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = [0u8; 2048];
        let _ = stream.read(&mut request);
        thread::sleep(delay);
        let _ = stream.write_all(response);
    });
    (format!("http://{address}"), handle)
}
fn client(origin: &str, max_bytes: usize) -> HttpClient {
    let mut config = HttpConfig::default();
    config.allow_origin(origin).unwrap();
    config.max_response_bytes = max_bytes;
    HttpClient::new(config).unwrap()
}

#[test]
fn loopback_get_requires_explicit_origin_and_returns_status_headers_and_bytes() {
    let (origin, server) = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Unit: test\r\nConnection: close\r\n\r\nhello",
        Duration::ZERO,
    );
    let control = OperationLimits::default();
    assert_eq!(
        HttpClient::new(HttpConfig::default())
            .unwrap()
            .get(&origin, &control)
            .unwrap_err()
            .code,
        "OriginNotAllowed"
    );
    let response = client(&origin, 5)
        .get(&format!("{origin}/data?x=1"), &control)
        .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");
    assert!(response
        .headers
        .iter()
        .any(|(name, value)| name == "x-unit" && value == b"test"));
    server.join().unwrap();
}

#[test]
fn response_length_and_streamed_body_are_bounded_and_redirects_stay_explicit() {
    for response in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\n123456".as_slice(),
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n123456".as_slice(),
    ] {
        let (origin, server) = serve(response, Duration::ZERO);
        assert_eq!(
            client(&origin, 5)
                .get(&origin, &OperationLimits::default())
                .unwrap_err()
                .code,
            "ByteLimitExceeded"
        );
        server.join().unwrap();
    }
    let (origin,server)=serve(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",Duration::ZERO);
    assert_eq!(
        client(&origin, 5)
            .get(&origin, &OperationLimits::default())
            .unwrap()
            .status,
        302
    );
    server.join().unwrap();
}

#[test]
fn read_timeout_deadline_and_cancellation_have_finite_loopback_boundaries() {
    let (origin, server) = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        Duration::from_millis(150),
    );
    let mut config = HttpConfig::default();
    config.allow_origin(&origin).unwrap();
    config.read_timeout = Duration::from_millis(20);
    assert!(HttpClient::new(config)
        .unwrap()
        .get(&origin, &OperationLimits::default())
        .is_err());
    server.join().unwrap();
    let (origin, server) = serve(
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
        Duration::from_millis(80),
    );
    let control = OperationLimits::default();
    let token = control.execution.execution.cancellation.clone();
    let cancelling = thread::spawn(move || {
        thread::sleep(Duration::from_millis(10));
        token.cancel();
    });
    assert_eq!(
        client(&origin, 5).get(&origin, &control).unwrap_err().code,
        "Cancelled"
    );
    cancelling.join().unwrap();
    server.join().unwrap();
}
