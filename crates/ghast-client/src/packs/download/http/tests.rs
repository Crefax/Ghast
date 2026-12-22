//! The response reader on canned bytes, and the request head of a few URL shapes.

use tokio::io::AsyncWriteExt;

use super::*;

/// Reads a response from `raw` (written in pieces of `piece` bytes, then closed) and returns
/// its status, announced length and body.
async fn read(raw: &[u8], piece: usize) -> Result<(u16, Option<u64>, Vec<u8>), String> {
    let (client, mut server) = tokio::io::duplex(64);
    let raw = raw.to_vec();
    tokio::spawn(async move {
        for p in raw.chunks(piece) {
            if server.write_all(p).await.is_err() {
                return;
            }
        }
        let _ = server.shutdown().await;
    });
    let mut r = read_response(Box::new(client)).await?;
    let mut body = Vec::new();
    while let Some(c) = r.body.chunk().await? {
        body.extend_from_slice(c);
    }
    Ok((r.status, r.length, body))
}

#[tokio::test]
async fn bodies_by_length_chunks_and_close() {
    for piece in [1, 3, 1000] {
        let r = read(
            b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npackEXTRA",
            piece,
        )
        .await
        .unwrap();
        assert_eq!(r, (200, Some(4), b"pack".to_vec()), "{piece}");
        let r = read(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 99\r\n\r\n\
              3;ext=1\r\npac\r\nA\r\nk012345678\r\n0\r\nX-Trailer: 1\r\n\r\n",
            piece,
        )
        .await
        .unwrap();
        assert_eq!(r, (200, None, b"pack012345678".to_vec()), "{piece}");
        let r = read(b"HTTP/1.0 200 OK\r\n\r\nto the end", piece)
            .await
            .unwrap();
        assert_eq!(r, (200, None, b"to the end".to_vec()), "{piece}");
        let r = read(
            b"HTTP/1.1 204 No Content\r\nContent-Length: 9\r\n\r\n",
            piece,
        )
        .await
        .unwrap();
        assert_eq!(r, (204, Some(0), Vec::new()), "{piece}");
    }
}

#[tokio::test]
async fn cut_and_broken_responses_fail() {
    for raw in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort"[..],
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\npack\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\npackk\r\n0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab",
        b"HTTP/1.1 200 OK\r\nContent-Le",
        b"not http at all\r\n\r\n",
    ] {
        assert!(
            read(raw, 1000).await.is_err(),
            "{}",
            String::from_utf8_lossy(raw)
        );
    }
}

#[tokio::test]
async fn interim_100_heads_are_skipped_up_to_a_bound() {
    for piece in [1, 3, 1000] {
        let r = read(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 100 Continue\r\nX: 1\r\n\r\n\
              HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npack",
            piece,
        )
        .await
        .unwrap();
        assert_eq!(r, (200, Some(4), b"pack".to_vec()), "{piece}");
    }
    // Five skipped heads, then a sixth 100 is an error rather than an endless read.
    let mut raw = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(6);
    raw.extend_from_slice(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npack");
    assert!(read(&raw, 1000).await.is_err());
    let mut raw = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(5);
    raw.extend_from_slice(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npack");
    assert_eq!(
        read(&raw, 1000).await.unwrap(),
        (200, Some(4), b"pack".to_vec())
    );
}

#[tokio::test]
async fn other_interim_heads_are_skipped_too() {
    for head in ["102 Processing", "103 Early Hints", "199 Odd"] {
        let raw = format!(
            "HTTP/1.1 {head}\r\nLink: </a>\r\n\r\n\
             HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\npack"
        );
        let r = read(raw.as_bytes(), 1000).await.unwrap();
        assert_eq!(r, (200, Some(4), b"pack".to_vec()), "{head}");
    }
    // A protocol switch nobody asked for is the answer itself.
    let r = read(b"HTTP/1.1 101 Switching Protocols\r\n\r\n", 1000).await;
    assert_eq!(r.unwrap().0, 101);
}

#[tokio::test]
async fn header_bytes_outside_utf_8_are_latin_1() {
    // An unrelated header with a Latin-1 byte does not matter.
    let r = read(
        b"HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=\"paquet\xe9.zip\"\r\n\
          Server: caf\xe9\r\nContent-Length: 4\r\n\r\npack",
        1000,
    )
    .await
    .unwrap();
    assert_eq!(r, (200, Some(4), b"pack".to_vec()));
    // `Location` is read as ISO-8859-1, like Java.
    let (client, mut server) = tokio::io::duplex(256);
    server
        .write_all(b"HTTP/1.1 302 Found\r\nLocation: /caf\xe9\r\nContent-Length: 0\r\n\r\n")
        .await
        .unwrap();
    let r = read_response(Box::new(client)).await.unwrap();
    assert_eq!((r.status, r.location.as_deref()), (302, Some("/caf\u{e9}")));
}

#[tokio::test]
async fn a_trickled_head_is_parsed_once() {
    let mut raw = b"HTTP/1.1 200 OK\r\nX-Long: ".to_vec();
    raw.extend_from_slice(&[b'a'; 4000]);
    raw.extend_from_slice(b"\r\nContent-Length: 4\r\n\r\npack");
    // Bare LF line ends are accepted too, and end the head the same way.
    let mut bare = b"HTTP/1.1 200 OK\nX-Long: ".to_vec();
    bare.extend_from_slice(&[b'a'; 4000]);
    bare.extend_from_slice(b"\nContent-Length: 4\n\npack");
    for raw in [raw, bare] {
        PARSES.with(|p| p.set(0));
        let r = read(&raw, 1).await.unwrap();
        assert_eq!(r, (200, Some(4), b"pack".to_vec()));
        let parses = PARSES.with(|p| p.get());
        assert!(parses <= 2, "{parses} parses");
    }
}

#[tokio::test]
async fn chunked_trailers_are_capped() {
    let body = |lines: usize| {
        let mut raw =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\npack\r\n0\r\n".to_vec();
        for i in 0..lines {
            raw.extend_from_slice(format!("X-T{i}: 1\r\n").as_bytes());
        }
        raw.extend_from_slice(b"\r\n");
        raw
    };
    assert_eq!(
        read(&body(100), 1000).await.unwrap(),
        (200, None, b"pack".to_vec())
    );
    assert!(read(&body(101), 1000).await.is_err());
}

#[test]
fn the_head_of_a_url() {
    let props = [("X-A", "1".to_owned())];
    let head = |url: &str| {
        String::from_utf8(request_head(&Url::parse(url).unwrap(), &props, JAVA_25).unwrap())
            .unwrap()
    };
    // The default port is left out, the fragment is never sent, an empty path is `/`.
    assert_eq!(
        head("https://packs.example:443?x#frag"),
        "GET /?x HTTP/1.1\r\nX-A: 1\r\nUser-Agent: Java/25\r\nHost: packs.example\r\n\
         Accept: */*\r\nConnection: keep-alive\r\n\r\n"
    );
    assert!(head("http://[2001:db8::1]:8080/a/b").contains("\r\nHost: [2001:db8::1]:8080\r\n"));
    let bad = [("X-Minecraft-Username", "a\r\nInjected: 1".to_owned())];
    assert!(request_head(&Url::parse("http://h/").unwrap(), &bad, JAVA_8).is_err());
}

#[test]
fn followed_statuses() {
    let followed: Vec<u16> = (100..600).filter(|&s| is_redirect(s)).collect();
    assert_eq!(followed, [300, 301, 302, 303, 307]);
}
