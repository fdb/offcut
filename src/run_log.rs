//! A file with every command and reply of one run.

use crate::job::Event;
use anyhow::{Context, Result};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub struct RunLog {
    file: File,
    start: Instant,
}

impl RunLog {
    pub fn create(folder: &Path) -> Result<Self> {
        fs::create_dir_all(folder)
            .with_context(|| format!("could not create {}", folder.display()))?;
        let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        Ok(Self {
            file: File::create(folder.join(format!("{seconds}.log")))?,
            start: Instant::now(),
        })
    }

    pub fn write(&mut self, event: &Event) {
        let ms = self.start.elapsed().as_millis();
        let _ = match event {
            Event::Stage(stage) => writeln!(self.file, "{ms} # {stage:?}"),
            Event::Finished(n) => writeln!(self.file, "{ms} # {n} strokes finished"),
            Event::Sent(body) => writeln!(self.file, "{ms} > {}", hex::encode(body)),
            Event::Received(body) => writeln!(self.file, "{ms} < {}", hex::encode(body)),
        };
    }
}
