use std::io::{self, Write};
use std::thread;

use anyhow::Result;
use syspulse_core::{Collector, MIN_INTERVAL, Snapshot, SortKey, select};

use crate::{format, output};

pub fn run(filter: Option<&str>, sort: SortKey, limit: usize) -> Result<()> {
    let mut collector = Collector::new()?;
    thread::sleep(MIN_INTERVAL);
    let snapshot = collector.collect()?;

    output::write(|out| print(out, &snapshot, filter, sort, limit))
}

fn print(
    out: &mut impl Write,
    snapshot: &Snapshot,
    filter: Option<&str>,
    sort: SortKey,
    limit: usize,
) -> io::Result<()> {
    let rows = select(&snapshot.processes, filter, sort);
    writeln!(
        out,
        "CPU {:.1} %   RAM {} de {}   {} procesos",
        snapshot.cpu_percent,
        format::bytes(snapshot.used_memory_bytes),
        format::bytes(snapshot.total_memory_bytes),
        rows.len(),
    )?;
    writeln!(
        out,
        "{:>7}  {:>6}  {:>10}  {:<10}  NOMBRE",
        "PID", "CPU %", "RAM", "ESTADO"
    )?;
    for process in rows.iter().take(limit) {
        writeln!(
            out,
            "{:>7}  {:>6.1}  {:>10}  {:<10}  {}",
            process.id.pid,
            process.cpu_percent,
            format::bytes(process.memory_bytes),
            format::state(process.suspended),
            process.name,
        )?;
    }
    Ok(())
}
