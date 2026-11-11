//! Independent byte-exact AMQP preface TCP latency benchmark client.
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

const HEADER: [u8; 8] = *b"AMQP\x00\x00\x09\x01";
const EXPECTED: [u8; 36] = [1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0, 5, 101, 110, 95, 85, 83, 206];
const WARMUP: usize = 30;
const SAMPLES: usize = 120;
const TRIALS: usize = 3;

fn one_request(addr: SocketAddr) -> io::Result<Duration> {
    let begin = Instant::now();
    let mut sock = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    sock.set_write_timeout(Some(Duration::from_secs(5)))?;
    sock.set_nodelay(true)?;
    sock.write_all(&HEADER)?;
    let mut actual = [0u8; 36];
    sock.read_exact(&mut actual)?;
    if actual != EXPECTED {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "noncanonical AMQP connection.start"));
    }
    let mut extra = [0u8; 1];
    if sock.read(&mut extra)? != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected extra frame after preface"));
    }
    Ok(begin.elapsed())
}

fn percentile(sorted_ns: &[u128], percentile: usize) -> u128 {
    assert!(!sorted_ns.is_empty());
    let rank = (sorted_ns.len() * percentile).div_ceil(100).saturating_sub(1);
    sorted_ns[rank]
}

fn run(label: &str, port: u16) -> io::Result<()> {
    if label.is_empty() || port == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "label and port required"));
    }
    let addr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    // Startup probe has no successful socket until the server is actually ready.
    // Count startup wait as neither warmup nor measurement.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
            Ok(socket) => {
                // This empty connection would consume one server admission and
                // violate a fixed connection budget. Never open a readiness probe.
                drop(socket);
                return Err(io::Error::other("unsafe readiness probe unexpectedly connected"));
            }
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => {
                // Try the first real request instead; retries only transient
                // connection refusal and do not count towards the 450 samples.
                break;
            }
        }
    }
    let mut first = true;
    for trial in 0..TRIALS {
        for _ in 0..WARMUP {
            let elapsed = if first {
                first = false;
                let deadline = Instant::now() + Duration::from_secs(20);
                loop {
                    match one_request(addr) {
                        Ok(x) => break x,
                        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused && Instant::now() < deadline => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(e) => return Err(e),
                    }
                }
            } else {
                one_request(addr)?
            };
            let _ = elapsed;
        }
        let wall = Instant::now();
        let mut nanos: Vec<u128> = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            nanos.push(one_request(addr)?.as_nanos());
        }
        let wall_s = wall.elapsed().as_secs_f64();
        nanos.sort_unstable();
        let avg_ns = nanos.iter().sum::<u128>() as f64 / nanos.len() as f64;
        let p50 = percentile(&nanos, 50) as f64 / 1000.0;
        let p95 = percentile(&nanos, 95) as f64 / 1000.0;
        let p99 = percentile(&nanos, 99) as f64 / 1000.0;
        println!(
            "BENCH_RESULT,backend={label},trial={},requests={},warmup={},rps={:.3},mean_us={:.3},p50_us={p50:.3},p95_us={p95:.3},p99_us={p99:.3},errors=0",
            trial+1, SAMPLES, WARMUP, SAMPLES as f64 / wall_s, avg_ns/1000.0
        );
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "usage: driver BACKEND PORT"));
    }
    let port = args[2].parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad port"))?;
    run(&args[1], port)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_frame_is_exact_36_bytes_with_end_marker() {
        assert_eq!(EXPECTED.len(), 36);
        assert_eq!(&EXPECTED[..7], &[1,0,0,0,0,0,28]);
        assert_eq!(&EXPECTED[7..11], &[0,10,0,10]);
        assert_eq!(EXPECTED[35], 0xce);
        assert_eq!(HEADER.len(), 8);
    }
    #[test]
    fn percentiles_use_nearest_rank() {
        let xs: Vec<u128> = (1..=100).collect();
        assert_eq!(percentile(&xs, 50),50);
        assert_eq!(percentile(&xs, 95),95);
        assert_eq!(percentile(&xs, 99),99);
    }
}
