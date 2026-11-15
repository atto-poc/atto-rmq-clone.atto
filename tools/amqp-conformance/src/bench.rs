//! AMQP 0-9-1 end-to-end load generator (std only, no Python).
//!
//! Usage: `amqp_bench HOST:PORT --msgs N --size BYTES [--confirm] [--manual-ack]`
//!
//! One consumer connection and one publisher connection on a fresh queue.
//! Throughput is measured from the first publish until the consumer has
//! received all N messages (end-to-end, not publish acceptance). With
//! `--confirm` the publisher waits for all broker confirms; with
//! `--manual-ack` the consumer acks every 100 messages (prefetch 1000).
use amqp_client::{Connection, Event, Reader};
use std::env;
use std::io;
use std::process::ExitCode;
use std::thread;
use std::time::Instant;

fn arg(args: &[String], name: &str, default: usize) -> usize {
    args.windows(2).find(|w| w[0] == name).and_then(|w| w[1].parse().ok()).unwrap_or(default)
}

fn run(addr: &str, msgs: usize, size: usize, confirm: bool, manual_ack: bool) -> io::Result<()> {
    let queue = format!("bench.{}.{}", std::process::id(), Instant::now().elapsed().as_nanos());
    let mut consumer = Connection::open(addr, "guest", "guest")?;
    consumer.channel_open(1)?;
    consumer.queue_declare_ok(1, &queue)?;
    if manual_ack { consumer.qos(1, 1000)?; }
    consumer.consume(1, &queue, "bench", !manual_ack)?;
    let receiver = thread::spawn(move || -> io::Result<Instant> {
        let mut got = 0usize;
        while got < msgs {
            if let Event::Deliver { message, .. } = consumer.next_event()? {
                got += 1;
                if manual_ack && (got % 100 == 0 || got == msgs) {
                    consumer.ack(1, message.delivery_tag, true)?;
                }
            }
        }
        let done = Instant::now();
        let _ = consumer.close();
        Ok(done)
    });

    let mut publisher = Connection::open(addr, "guest", "guest")?;
    publisher.channel_open(1)?;
    if confirm { publisher.confirm_select(1)?; }
    let body = vec![b'm'; size];
    let start = Instant::now();
    for _ in 0..msgs { publisher.publish(1, "", &queue, false, &body)?; }
    if confirm {
        let mut confirmed = 0u64;
        while (confirmed as usize) < msgs {
            if let Event::Method { class: 60, method: 80, args, .. } = publisher.next_event()? {
                confirmed = Reader::new(&args).u64()?;
            }
        }
    }
    let done = receiver.join().expect("consumer panicked")?;
    let secs = done.duration_since(start).as_secs_f64();
    println!(
        "amqp msgs={msgs} size={size} confirm={confirm} manual_ack={manual_ack} seconds={secs:.3} rate={:.0}",
        msgs as f64 / secs
    );
    let _ = publisher.close();
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let Some(addr) = args.get(1) else {
        eprintln!("usage: amqp_bench HOST:PORT --msgs N --size BYTES [--confirm] [--manual-ack]");
        return ExitCode::from(2);
    };
    let confirm = args.iter().any(|a| a == "--confirm");
    let manual = args.iter().any(|a| a == "--manual-ack");
    match run(addr, arg(&args, "--msgs", 100_000), arg(&args, "--size", 16), confirm, manual) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("amqp_bench: {e}"); ExitCode::from(1) }
    }
}
