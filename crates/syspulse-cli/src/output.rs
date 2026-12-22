use std::io::{self, BufWriter, ErrorKind, StdoutLock, Write};

use anyhow::{Context, Result};

pub fn write(print: impl FnOnce(&mut BufWriter<StdoutLock>) -> io::Result<()>) -> Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    match print(&mut out).and_then(|()| out.flush()) {
        // El lector cerró la tubería ("syspulse list | head"): no es un fallo.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result.context("no se pudo escribir la salida"),
    }
}
