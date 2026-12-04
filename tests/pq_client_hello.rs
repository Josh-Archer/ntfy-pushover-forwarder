//! Captures the TLS ClientHello that the forwarder's HTTP client sends and checks that the
//! hybrid post-quantum group X25519MLKEM768 (0x11ec) is offered first and carries a key share.

use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

const X25519MLKEM768: u16 = 0x11ec;
const X25519: u16 = 0x001d;

struct Hello {
    groups: Vec<u16>,
    key_shares: Vec<u16>,
}

async fn read_client_hello(sock: &mut tokio::net::TcpStream) -> Hello {
    let mut hdr = [0u8; 5];
    sock.read_exact(&mut hdr).await.unwrap();
    assert_eq!(hdr[0], 0x16, "handshake record");
    let len = u16::from_be_bytes([hdr[3], hdr[4]]) as usize;
    let mut body = vec![0u8; len];
    sock.read_exact(&mut body).await.unwrap();
    assert_eq!(body[0], 1, "ClientHello");
    let mut p = 4 + 2 + 32;
    p += 1 + body[p] as usize; // session id
    p += 2 + u16::from_be_bytes([body[p], body[p + 1]]) as usize; // cipher suites
    p += 1 + body[p] as usize; // compression
    let ext_end = p + 2 + u16::from_be_bytes([body[p], body[p + 1]]) as usize;
    p += 2;
    let (mut groups, mut key_shares) = (vec![], vec![]);
    while p < ext_end {
        let ty = u16::from_be_bytes([body[p], body[p + 1]]);
        let l = u16::from_be_bytes([body[p + 2], body[p + 3]]) as usize;
        let e = &body[p + 4..p + 4 + l];
        match ty {
            0x000a => {
                for c in e[2..].chunks(2) {
                    groups.push(u16::from_be_bytes([c[0], c[1]]));
                }
            }
            0x0033 => {
                let mut q = 2;
                while q < e.len() {
                    key_shares.push(u16::from_be_bytes([e[q], e[q + 1]]));
                    q += 4 + u16::from_be_bytes([e[q + 2], e[q + 3]]) as usize;
                }
            }
            _ => {}
        }
        p += 4 + l;
    }
    Hello { groups, key_shares }
}

fn check(name: &str, h: &Hello) {
    println!(
        "{name}: groups={:04x?} key_shares={:04x?}",
        h.groups, h.key_shares
    );
    assert_eq!(
        h.groups.first(),
        Some(&X25519MLKEM768),
        "{name}: PQ group first"
    );
    assert!(
        h.groups.contains(&X25519),
        "{name}: X25519 fallback offered"
    );
    assert!(
        h.key_shares.contains(&X25519MLKEM768),
        "{name}: PQ key share sent"
    );
}

#[tokio::test]
async fn http_client_offers_x25519mlkem768_first() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut s, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept())
            .await
            .expect("client never connected to the local listener")
            .unwrap();
        read_client_hello(&mut s).await
    });
    // Same client stack as Forwarder::new. no_proxy: a proxy set in the environment would take the
    // connection away from the listener.
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let _ = client
        .get(format!("https://localhost:{port}/"))
        .send()
        .await;
    check("reqwest", &server.await.unwrap());
}
