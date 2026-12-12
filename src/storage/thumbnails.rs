use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

const MAX_GPU_TEXTURES: usize = 160;
const MAX_CONCURRENT_FETCHES: usize = 6;
const MAX_UPLOADS_PER_FRAME: usize = 8;

enum ThumbState {
    Loading,
    Ready(TextureHandle),
    Failed,
}

struct DecodedThumb {
    url: String,
    image: Option<ColorImage>,
}

/// Non-blocking lazy thumbnail loader with local disk cache and bounded GPU texture LRU.
pub struct ThumbnailCache {
    cache_dir: PathBuf,
    http: reqwest::Client,
    runtime: Handle,
    semaphore: Arc<Semaphore>,
    states: HashMap<String, ThumbState>,
    lru_order: VecDeque<String>,
    tx: mpsc::Sender<DecodedThumb>,
    rx: mpsc::Receiver<DecodedThumb>,
}

impl ThumbnailCache {
    pub fn new(cache_dir: PathBuf, runtime: Handle) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let http = reqwest::Client::builder()
            .user_agent("VLC/3.0.21 LibVLC/3.0.21")
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let (tx, rx) = mpsc::channel();
        Self {
            cache_dir,
            http,
            runtime,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
            states: HashMap::new(),
            lru_order: VecDeque::new(),
            tx,
            rx,
        }
    }

    /// Uploads recently decoded thumbnails to GPU (capped per frame to keep 60 FPS).
    pub fn poll_uploads(&mut self, ctx: &Context) {
        for _ in 0..MAX_UPLOADS_PER_FRAME {
            let Ok(item) = self.rx.try_recv() else {
                break;
            };
            match item.image {
                Some(color_img) => {
                    let handle = ctx.load_texture(
                        format!("thumb:{}", fnv1a_hex(&item.url)),
                        color_img,
                        TextureOptions::LINEAR,
                    );
                    self.states.insert(item.url.clone(), ThumbState::Ready(handle));
                    self.lru_order.push_back(item.url);
                    self.evict_if_needed();
                }
                None => {
                    self.states.insert(item.url, ThumbState::Failed);
                }
            }
        }
    }

    /// Returns a GPU texture handle if loaded, or queues a background disk/network load.
    pub fn get_or_request(&mut self, ctx: &Context, url: &str) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        match self.states.get(url) {
            Some(ThumbState::Ready(handle)) => return Some(handle.clone()),
            Some(ThumbState::Loading) | Some(ThumbState::Failed) => return None,
            None => {}
        }

        self.states.insert(url.to_string(), ThumbState::Loading);

        let url_owned = url.to_string();
        let disk_path = self.cache_dir.join(format!("{}.png", fnv1a_hex(url)));
        let http = self.http.clone();
        let sem = self.semaphore.clone();
        let tx = self.tx.clone();
        let repaint_ctx = ctx.clone();

        self.runtime.spawn(async move {
            let _permit = match sem.acquire().await {
                Ok(p) => p,
                Err(_) => return,
            };

            let decoded = load_or_fetch_image(&http, &url_owned, &disk_path).await;
            let _ = tx.send(DecodedThumb {
                url: url_owned,
                image: decoded,
            });
            repaint_ctx.request_repaint();
        });

        None
    }

    pub fn ready_count(&self) -> usize {
        self.states
            .values()
            .filter(|s| matches!(s, ThumbState::Ready(_)))
            .count()
    }

    fn evict_if_needed(&mut self) {
        while self.lru_order.len() > MAX_GPU_TEXTURES {
            if let Some(oldest) = self.lru_order.pop_front() {
                self.states.remove(&oldest);
            }
        }
    }
}

async fn load_or_fetch_image(
    http: &reqwest::Client,
    url: &str,
    disk_path: &PathBuf,
) -> Option<ColorImage> {
    if let Ok(bytes) = tokio::fs::read(disk_path).await {
        if let Some(img) = decode_to_color_image(&bytes, false, None) {
            return Some(img);
        }
    }

    let resp = http.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }

    let save_path = disk_path.clone();
    tokio::task::spawn_blocking(move || decode_to_color_image(&bytes, true, Some(&save_path)))
        .await
        .ok()
        .flatten()
}

fn decode_to_color_image(
    bytes: &[u8],
    resize_and_save: bool,
    save_path: Option<&PathBuf>,
) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if resize_and_save && (img.width() > 180 || img.height() > 240) {
        img.thumbnail(180, 240)
    } else {
        img
    };
    if resize_and_save {
        if let Some(path) = save_path {
            let _ = img.save_with_format(path, image::ImageFormat::Png);
        }
    }
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}
