use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::player::FrameStats;

#[derive(Debug, Clone, Serialize, Default)]
pub struct ChannelCheck {
    pub name: String,
    pub stream_id: i64,
    pub video_w: i32,
    pub video_h: i32,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_samplerate: i32,
    pub frames_rendered: u64,
    pub time_pos_start: f64,
    pub time_pos_end: f64,
    pub fbo_stats: Option<FrameStats>,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct VodSeekCheck {
    pub name: String,
    pub stream_id: i64,
    pub duration: f64,
    pub time_before_seek: f64,
    pub time_after_seek: f64,
    pub hash_before: u64,
    pub hash_after: u64,
    pub fbo_stats_after: Option<FrameStats>,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SmokeReport {
    pub auth_ok: bool,
    pub live_count: usize,
    pub vod_count: usize,
    pub series_count: usize,
    pub thumbnails_loaded: usize,
    pub live_channels: Vec<ChannelCheck>,
    pub fullscreen_captured: bool,
    pub vod_seek: Option<VodSeekCheck>,
    pub series_episode: Option<ChannelCheck>,
    pub screenshots: Vec<String>,
    pub errors: Vec<String>,
    pub overall_passed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmokeStage {
    StartLogin,
    WaitSync,
    PlayLive1,
    WaitLive1Advance,
    CaptureDockedLive,
    EnterFullscreen,
    CaptureFullscreenLive,
    PlayLive2,
    WaitLive2,
    PlayLive3,
    WaitLive3,
    PlayVod,
    WaitVodInitial,
    WaitVodSeeked,
    CaptureVodSeeked,
    OpenArabicSeries,
    WaitSeriesInfo,
    WaitSeriesEpisode,
    CaptureSeriesRtl,
    Done,
}

pub struct SmokeTestDriver {
    pub screenshot_dir: PathBuf,
    pub stage: SmokeStage,
    pub stage_started: Instant,
    pub report: SmokeReport,
    pub pending_screenshot_name: Option<String>,
    pub temp_time_start: f64,
    pub temp_hash_before: u64,
    pub temp_vod_name: String,
    pub temp_vod_id: i64,
    pub temp_live_name: String,
    pub temp_live_id: i64,
    pub live_candidates: Vec<(i64, String)>,
    pub finished_exit_code: Option<i32>,
}

impl SmokeTestDriver {
    pub fn new(screenshot_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&screenshot_dir);
        Self {
            screenshot_dir,
            stage: SmokeStage::StartLogin,
            stage_started: Instant::now(),
            report: SmokeReport::default(),
            pending_screenshot_name: None,
            temp_time_start: 0.0,
            temp_hash_before: 0,
            temp_vod_name: String::new(),
            temp_vod_id: 0,
            temp_live_name: String::new(),
            temp_live_id: 0,
            live_candidates: Vec::new(),
            finished_exit_code: None,
        }
    }

    pub fn transition(&mut self, next: SmokeStage) {
        self.stage = next;
        self.stage_started = Instant::now();
    }

    pub fn stage_elapsed(&self) -> Duration {
        self.stage_started.elapsed()
    }

    pub fn save_screenshot_image(&mut self, name: &str, image: &egui::ColorImage) {
        let path = self.screenshot_dir.join(name);
        let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
        if let Some(buf) =
            image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, rgba)
        {
            if buf.save(&path).is_ok() {
                self.report
                    .screenshots
                    .push(path.to_string_lossy().into_owned());
            }
        }
    }

    pub fn write_report_and_finish(&mut self) -> i32 {
        let live_ok = self.report.live_channels.len() >= 3
            && self.report.live_channels.iter().all(|c| c.passed);
        let vod_ok = self
            .report
            .vod_seek
            .as_ref()
            .map(|v| v.passed)
            .unwrap_or(false);
        let series_ok = self
            .report
            .series_episode
            .as_ref()
            .map(|s| s.passed)
            .unwrap_or(false);

        self.report.overall_passed = self.report.auth_ok
            && self.report.live_count > 100
            && self.report.vod_count > 100
            && self.report.series_count > 100
            && live_ok
            && self.report.fullscreen_captured
            && vod_ok
            && series_ok
            && self.report.errors.is_empty();

        let report_path = self.screenshot_dir.join("smoke_report.json");
        if let Ok(json) = serde_json::to_string_pretty(&self.report) {
            let _ = std::fs::write(&report_path, json);
        }
        let code = if self.report.overall_passed { 0 } else { 1 };
        self.finished_exit_code = Some(code);
        code
    }

    pub fn fbo_dump_path(&self, filename: &str) -> PathBuf {
        Path::new(&self.screenshot_dir).join(filename)
    }
}
