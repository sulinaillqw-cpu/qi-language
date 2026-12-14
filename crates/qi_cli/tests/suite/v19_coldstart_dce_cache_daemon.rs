use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("qi_v19_{tag}_{}_{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

#[test]
fn dce_shrinks_qi_std_artifacts_dramatically_and_no_dce_preserves_full_stdlib() {
    let dir = temp_dir("dce");
    let src = dir.join("dec_only.qi");
    fs::write(
        &src,
        r#"import qi_std.decimal as dec

pub fun add_cents(a: Int, b: Int) -> String {
    let da = dec.unwrap_or(dec.from_cents(a), dec.Decimal(mantissa: 0, scale: 2))
    let db = dec.unwrap_or(dec.from_cents(b), dec.Decimal(mantissa: 0, scale: 2))
    return dec.add_or(da, db, dec.Decimal(mantissa: 0, scale: 2)).format()
}

fun main() {
    println(add_cents(1999, 2501))
}
"#,
    )
    .unwrap();

    let pruned_out = dir.join("pruned.lybc");
    let full_out = dir.join("full.lybc");

    let build_pruned = Command::new(qi_bin())
        .args(["build", src.to_str().unwrap(), "--out", pruned_out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        build_pruned.status.success(),
        "DCE build failed: {}",
        String::from_utf8_lossy(&build_pruned.stderr)
    );

    let build_full = Command::new(qi_bin())
        .args([
            "build",
            src.to_str().unwrap(),
            "--no-dce",
            "--out",
            full_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        build_full.status.success(),
        "--no-dce build failed: {}",
        String::from_utf8_lossy(&build_full.stderr)
    );

    let pruned_sz = fs::metadata(&pruned_out).unwrap().len();
    let full_sz = fs::metadata(&full_out).unwrap().len();
    assert!(
        pruned_sz * 2 < full_sz,
        "expected DCE to shrink artifact >2x (pruned={pruned_sz}B, full={full_sz}B)"
    );

    // Both artifacts produce identical output.
    for art in [&pruned_out, &full_out] {
        let run = Command::new(qi_bin())
            .args(["run-artifact", art.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(run.status.success());
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "45.00");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn disk_cache_populates_reuses_and_self_heals_corrupted_entries() {
    let dir = temp_dir("cache");
    let cache_dir = dir.join("qicache");
    let src = dir.join("app.qi");
    fs::write(
        &src,
        r#"import qi_std.decimal as dec

fun main() {
    let a = dec.unwrap_or(dec.from_cents(1250), dec.Decimal(mantissa: 0, scale: 2))
    let b = dec.unwrap_or(dec.from_cents(750), dec.Decimal(mantissa: 0, scale: 2))
    println(dec.add_or(a, b, a).format())
}
"#,
    )
    .unwrap();

    // 1. Cold run with --no-cache creates zero cache files.
    let no_cache_run = Command::new(qi_bin())
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap(), "--no-cache"])
        .output()
        .unwrap();
    assert!(no_cache_run.status.success());
    assert_eq!(String::from_utf8_lossy(&no_cache_run.stdout).trim(), "20.00");
    assert!(!cache_dir.exists());

    // 2. Default run populates .qi-cache.
    let run1 = Command::new(qi_bin())
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run1.status.success());
    assert_eq!(String::from_utf8_lossy(&run1.stdout).trim(), "20.00");

    let mut entries = Vec::new();
    for bucket in fs::read_dir(&cache_dir).unwrap() {
        let bp = bucket.unwrap().path();
        if bp.is_dir() {
            for f in fs::read_dir(&bp).unwrap() {
                let fp = f.unwrap().path();
                if fp.extension().and_then(|e| e.to_str()) == Some("qicache") {
                    entries.push(fp);
                }
            }
        }
    }
    assert_eq!(entries.len(), 1, "expected 1 .qicache entry");

    // 3. Corrupt cache payload -> next run must self-heal transparently and still print 20.00.
    let mut raw = fs::read(&entries[0]).unwrap();
    *raw.last_mut().unwrap() ^= 0xAA;
    fs::write(&entries[0], &raw).unwrap();

    let run2 = Command::new(qi_bin())
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run2.status.success());
    assert_eq!(String::from_utf8_lossy(&run2.stdout).trim(), "20.00");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opt_in_daemon_serves_check_and_run_and_stops_cleanly() {
    let dir = temp_dir("daemon");
    let state_file = dir.join("daemon_state.json");
    let cache_dir = dir.join("cache");
    let src = dir.join("hello.qi");
    fs::write(
        &src,
        "import qi_std.decimal as dec\nfun main() {\n    let d = dec.unwrap_or(dec.from_whole(7), dec.Decimal(mantissa: 0, scale: 0))\n    println(d.format())\n}\n",
    )
    .unwrap();

    // Initially not running.
    let st0 = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    assert!(st0.status.success());
    let v0: serde_json::Value = serde_json::from_slice(&st0.stdout).unwrap();
    assert_eq!(v0["running"], serde_json::json!(false));

    // Explicitly start daemon with short idle timeout.
    let started = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "start", "--idle-secs", "120", "--json"])
        .output()
        .unwrap();
    assert!(
        started.status.success(),
        "daemon start failed: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    let vs: serde_json::Value = serde_json::from_slice(&started.stdout).unwrap();
    assert_eq!(vs["running"], serde_json::json!(true));

    // Forward `qi check --json --daemon` and `qi run --daemon`.
    let chk = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["check", src.to_str().unwrap(), "--json", "--daemon"])
        .output()
        .unwrap();
    assert!(chk.status.success());
    let vchk: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    assert_eq!(vchk["ok"], serde_json::json!(true));

    let run = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap(), "--daemon"])
        .output()
        .unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "7");

    // Verify requests_served >= 2, JQN1 UDP active, and Wave-Particle hot slots populated.
    let st1 = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    assert!(st1.status.success());
    let v1: serde_json::Value = serde_json::from_slice(&st1.stdout).unwrap();
    assert_eq!(v1["running"], serde_json::json!(true));
    assert!(v1["udp_port"].as_u64().unwrap_or(0) > 0);
    assert!(v1["requests_served"].as_u64().unwrap_or(0) >= 2);
    let jqn_total = v1["jqn_stream_requests"].as_u64().unwrap_or(0)
        + v1["jqn_udp_requests"].as_u64().unwrap_or(0);
    assert!(jqn_total >= 2);

    // Second run hits Wave-Particle in-memory hot slot.
    let run_hot = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap(), "--daemon"])
        .output()
        .unwrap();
    assert!(run_hot.status.success());
    assert_eq!(String::from_utf8_lossy(&run_hot.stdout).trim(), "7");

    let st_hot = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    let v_hot: serde_json::Value = serde_json::from_slice(&st_hot.stdout).unwrap();
    assert!(
        v_hot["hot_cache_hits"].as_u64().unwrap_or(0) >= 1,
        "expected Wave-Particle hot cache hit, got: {v_hot}"
    );

    // Rapid same-length live edit -> Particle Jump must invalidate hot slot immediately!
    fs::write(
        &src,
        "import qi_std.decimal as dec\nfun main() {\n    let d = dec.unwrap_or(dec.from_whole(8), dec.Decimal(mantissa: 0, scale: 0))\n    println(d.format())\n}\n",
    )
    .unwrap();
    let run_edited = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap(), "--daemon"])
        .output()
        .unwrap();
    assert!(run_edited.status.success());
    assert_eq!(String::from_utf8_lossy(&run_edited.stdout).trim(), "8");

    // Oversized > 60 KiB output must transparently fall back from JQN1 UDP to JQN1 Stream!
    let big_src = dir.join("big_output.qi");
    fs::write(
        &big_src,
        r#"fun main() {
    let chunk = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    let i = 0
    while i < 1100 {
        println(chunk)
        i = i + 1
    }
}
"#,
    )
    .unwrap();
    let run_big = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", big_src.to_str().unwrap(), "--daemon"])
        .output()
        .unwrap();
    assert!(
        run_big.status.success(),
        "oversized fallback failed: {}",
        String::from_utf8_lossy(&run_big.stderr)
    );
    assert!(
        run_big.stdout.len() > 65_000,
        "expected >65KB output via JQN1 stream fallback, got {}B",
        run_big.stdout.len()
    );

    // Direct protocol checks against live daemon:
    //  (a) 1-bit CRC-32 tamper over UDP is rejected cleanly and daemon stays healthy
    //  (b) Persistent Keep-Alive JQN1 Stream serves 20 requests over 1 TCP connection
    //  (c) Legacy JSON TCP remains 100% backward compatible
    {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::{SocketAddr, TcpStream, UdpSocket};
        use std::time::Duration;

        let state_raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_file).unwrap()).unwrap();
        let tcp_port = state_raw["port"].as_u64().unwrap() as u16;
        let udp_port = state_raw["udp_port"].as_u64().unwrap() as u16;
        let token_hex = state_raw["token"].as_str().unwrap();
        let mut tok_bytes = [0u8; 32];
        for i in 0..32 {
            tok_bytes[i] = u8::from_str_radix(&token_hex[i * 2..i * 2 + 2], 16).unwrap();
        }

        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in bytes {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if (crc & 1) != 0 {
                        0xEDB8_8320 ^ (crc >> 1)
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }

        fn pack_jqn(seq: u32, payload: &[u8]) -> Vec<u8> {
            let mut pkt = Vec::with_capacity(24 + payload.len());
            pkt.extend_from_slice(&0x314E_514Au32.to_le_bytes());
            pkt.extend_from_slice(&2u16.to_le_bytes());
            pkt.extend_from_slice(&2u16.to_le_bytes());
            pkt.extend_from_slice(&seq.to_le_bytes());
            pkt.extend_from_slice(&0u16.to_le_bytes());
            pkt.extend_from_slice(&0x0100u16.to_le_bytes());
            pkt.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            pkt.extend_from_slice(&0u32.to_le_bytes());
            pkt.extend_from_slice(payload);
            let c = crc32(&pkt);
            pkt[20..24].copy_from_slice(&c.to_le_bytes());
            pkt
        }

        let mut dispatch_pay = Vec::new();
        dispatch_pay.extend_from_slice(&tok_bytes);
        dispatch_pay.push(3u8); // OP_DISPATCH
        let cwd_s = dir.to_string_lossy();
        dispatch_pay.extend_from_slice(&(cwd_s.len() as u32).to_le_bytes());
        dispatch_pay.extend_from_slice(cwd_s.as_bytes());
        dispatch_pay.extend_from_slice(&2u16.to_le_bytes());
        for arg in ["run", "hello.qi"] {
            dispatch_pay.extend_from_slice(&(arg.len() as u32).to_le_bytes());
            dispatch_pay.extend_from_slice(arg.as_bytes());
        }

        // (a) 1-bit CRC-32 tamper over UDP -> rejected with STATUS_ERR (1)
        let udp = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut bad_pkt = pack_jqn(777, &dispatch_pay);
        *bad_pkt.last_mut().unwrap() ^= 0x01;
        udp.send_to(&bad_pkt, SocketAddr::from(([127, 0, 0, 1], udp_port)))
            .unwrap();
        let mut rbuf = [0u8; 2048];
        let (n, _) = udp.recv_from(&mut rbuf).unwrap();
        assert!(n >= 26 && &rbuf[..4] == b"JQN1");
        assert_eq!(rbuf[24], 1u8, "tampered UDP packet must return STATUS_ERR");

        // (b) Persistent Keep-Alive JQN1 Stream: 20 sequential RPCs over 1 socket!
        let mut ka = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], tcp_port))).unwrap();
        ka.set_nodelay(true).unwrap();
        ka.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        for seq in 1..=20u32 {
            let pkt = pack_jqn(seq, &dispatch_pay);
            ka.write_all(&pkt).unwrap();
            ka.flush().unwrap();
            let mut hdr = [0u8; 24];
            ka.read_exact(&mut hdr).unwrap();
            assert_eq!(&hdr[..4], b"JQN1");
            let plen = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]) as usize;
            let mut body = vec![0u8; plen];
            ka.read_exact(&mut body).unwrap();
            assert_eq!(body[0], 0u8, "expected STATUS_OK on keep-alive seq {seq}");
            let out_len = u32::from_le_bytes([body[1], body[2], body[3], body[4]]) as usize;
            let out = std::str::from_utf8(&body[5..5 + out_len]).unwrap().trim();
            assert_eq!(out, "8");
        }
        drop(ka);

        // (c) Legacy JSON TCP compatibility
        let mut legacy =
            TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], tcp_port))).unwrap();
        legacy.set_nodelay(true).unwrap();
        let req_json = serde_json::json!({
            "token": token_hex,
            "cmd": "dispatch",
            "cwd": cwd_s,
            "args": ["run", "hello.qi"],
        })
        .to_string()
            + "\n";
        legacy.write_all(req_json.as_bytes()).unwrap();
        legacy.flush().unwrap();
        let mut line = String::new();
        BufReader::new(legacy).read_line(&mut line).unwrap();
        let resp: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(resp["ok"], serde_json::json!(true));
        assert_eq!(resp["output"].as_str().unwrap().trim(), "8");
    }

    // Stop cleanly.
    let stopped = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "stop"])
        .output()
        .unwrap();
    assert!(stopped.status.success());

    let st2 = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    let v2: serde_json::Value = serde_json::from_slice(&st2.stdout).unwrap();
    assert_eq!(v2["running"], serde_json::json!(false));

    let _ = fs::remove_dir_all(&dir);
}
