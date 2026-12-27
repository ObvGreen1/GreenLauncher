//! Loads mod icons and screenshot thumbnails in the background and keeps them as textures.

use crate::net;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

const WORKERS: usize = 6;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Hash, PartialEq, Eq)]
pub enum Source {
    Url(String),
    File(PathBuf),
    /// A file inside a zip or jar.
    Zipped(PathBuf, String),
}

enum Slot {
    Loading,
    Ready(TextureHandle),
    Failed,
}

pub struct Icons {
    slots: HashMap<(Source, u32), Slot>,
    queue: VecDeque<(Source, u32)>,
    active: usize,
    tx: Sender<((Source, u32), Option<ColorImage>)>,
    rx: Receiver<((Source, u32), Option<ColorImage>)>,
}

fn read(source: &Source) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    match source {
        Source::Url(url) => return net::get_bytes(url, MAX_BYTES).ok(),
        Source::File(path) => {
            std::fs::File::open(path).ok()?.take(MAX_BYTES).read_to_end(&mut out).ok()?;
        }
        Source::Zipped(path, inner) => {
            let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
            zip.by_name(inner).ok()?.take(MAX_BYTES).read_to_end(&mut out).ok()?;
        }
    }
    Some(out)
}

fn decode(bytes: &[u8], size: u32) -> Option<ColorImage> {
    let image = image::load_from_memory(bytes).ok()?;
    // Small pixel-art icons are left as they are; only large images are reduced.
    let image = if image.width() > size || image.height() > size { image.thumbnail(size, size) } else { image };
    let rgba = image.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba))
}

impl Icons {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { slots: HashMap::new(), queue: VecDeque::new(), active: 0, tx, rx }
    }

    /// Returns the texture once it is ready; the first call starts loading it.
    pub fn get(&mut self, ctx: &egui::Context, source: Source, size: u32) -> Option<TextureHandle> {
        while let Ok((key, image)) = self.rx.try_recv() {
            self.active = self.active.saturating_sub(1);
            let slot = match image {
                Some(image) => Slot::Ready(ctx.load_texture("icon", image, TextureOptions::LINEAR)),
                None => Slot::Failed,
            };
            self.slots.insert(key, slot);
        }
        let key = (source, size);
        let found = match self.slots.get(&key) {
            Some(Slot::Ready(texture)) => Some(texture.clone()),
            Some(_) => None,
            None => {
                self.slots.insert(key.clone(), Slot::Loading);
                self.queue.push_back(key);
                None
            }
        };
        while self.active < WORKERS {
            // Newest requests first: they are the ones on screen.
            let Some(key) = self.queue.pop_back() else { break };
            self.active += 1;
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let image = read(&key.0).and_then(|bytes| decode(&bytes, key.1));
                let _ = tx.send((key, image));
                ctx.request_repaint();
            });
        }
        found
    }
}
