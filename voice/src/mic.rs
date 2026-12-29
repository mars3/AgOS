//! Микрофон открыт ровно столько, сколько живёт `Mic`.

use crate::wire::{MAX_SAMPLES, samples};
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// `arecord` из alsa-utils. Он работает и с голым ALSA, и поверх PipeWire.
pub const COMMAND: &[&str] = &["arecord", "-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"];

pub struct Mic {
    child: Child,
    heard: Arc<Mutex<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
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
        let heard = Arc::new(Mutex::new(Vec::new()));
        let to = heard.clone();
        let reader = std::thread::spawn(move || {
            // Больше предела не читаем: запись остановится сама.
            let mut out = out.take(MAX_SAMPLES as u64 * 2);
            let mut part = [0; 4096];
            while let Ok(n @ 1..) = out.read(&mut part) {
                to.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&part[..n]);
            }
        });
        Ok(Mic { child, heard, reader: Some(reader) })
    }

    /// Записанное после первых `from` отсчётов.
    pub fn since(&self, from: usize) -> Vec<i16> {
        let all = self.heard.lock().unwrap_or_else(|e| e.into_inner());
        samples(all.get(from * 2..all.len() & !1).unwrap_or_default())
    }

    /// Закрывает микрофон и отдаёт записанное. Пусто, если микрофона нет.
    pub fn finish(mut self) -> Vec<i16> {
        self.close();
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
        self.since(0)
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
