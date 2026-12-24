//! Микрофон открыт ровно столько, сколько живёт `Mic`.

use crate::wire::{MAX_SAMPLES, samples};
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;

/// `arecord` из alsa-utils. Он работает и с голым ALSA, и поверх PipeWire.
pub const COMMAND: &[&str] = &["arecord", "-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"];

pub struct Mic {
    child: Child,
    reader: Option<JoinHandle<Vec<u8>>>,
}

impl Mic {
    pub fn open(command: &[String]) -> io::Result<Mic> {
        let (program, args) = command.split_first().ok_or(io::ErrorKind::InvalidInput)?;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let out = child.stdout.take().expect("вывод перенаправлен");
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            // Больше предела не читаем: запись остановится сама.
            let _ = out.take(MAX_SAMPLES as u64 * 2).read_to_end(&mut bytes);
            bytes
        });
        Ok(Mic { child, reader: Some(reader) })
    }

    /// Закрывает микрофон и отдаёт записанное. Пусто, если микрофона нет.
    pub fn finish(mut self) -> Vec<i16> {
        self.close();
        let bytes = self.reader.take().and_then(|r| r.join().ok()).unwrap_or_default();
        samples(&bytes)
    }

    fn close(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.close();
    }
}
