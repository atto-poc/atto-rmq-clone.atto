//! Host-only process probe for the durable-queue reference model.
//! The parent test delivers a real OS kill after a fsync-backed operation.
use atto_rmq_classic_model::durable_queue::DurableQueueOwner;
use std::env;
use std::error::Error;
use std::io::{self, Write};
use std::path::Path;

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args();
    let _binary = args.next();
    let mode = args.next().ok_or("expected mode")?;
    let dir = args.next().ok_or("expected queue directory")?;
    if args.next().is_some() {
        return Err("unexpected arguments".into());
    }
    let mut owner = DurableQueueOwner::open(Path::new(&dir))?;
    let generation = owner.generation();
    match mode.as_str() {
        "append-hold" => {
            let id = owner.enqueue(generation, b"confirmed-payload")?;
            println!("ACKED id={id} generation={generation}");
        }
        "reserve-hold" => {
            let reserved = owner.reserve(generation)?.ok_or("no message to reserve")?;
            println!("RESERVED id={} generation={generation}", reserved.id);
        }
        "settle-hold" => {
            let reserved = owner.reserve(generation)?.ok_or("no message to settle")?;
            owner.ack(generation, reserved.id)?;
            println!("SETTLED id={} generation={generation}", reserved.id);
        }
        _ => return Err("unexpected probe mode".into()),
    }
    // All durability work happened before the receipt was printed. The test
    // now sends SIGKILL, not a normal clean shutdown.
    io::stdout().flush()?;
    loop {
        std::thread::park();
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("durable_queue_child failed: {error}");
        std::process::exit(2);
    }
}
