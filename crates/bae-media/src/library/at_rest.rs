//! The pictures that show soon after the time indicator, decoded before anybody plays: else
//! playback that starts there waits for them. When this is done:
//!
//! - While nobody plays, drags, types or exports. What is being decoded when somebody does is
//!   the last; after a drag or a key it goes on by itself.
//! - On threads of low priority, as many as a quarter of the processor's, four at most.
//! - Not on a battery, nor while memory is short.
//! - Not from a file on a server or one that is only in the cloud: nobody asked to read it. A
//!   Photoshop file on a server that is open already is in memory, and its layers are decoded
//!   from there.
//! - In what the cache of decoded frames has free: nothing is dropped for them, and they are
//!   the first to go ([`FrameCache::later`]).

use super::*;
use std::sync::atomic::AtomicUsize;

/// `BAE_PICTURES_AT_REST=0`: never, to measure what it brings.
static WANTED: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("BAE_PICTURES_AT_REST").is_none_or(|v| v != "0"));

/// What it goes by. (Tests have their own: the computer they run on is as it is.)
#[derive(Clone, Copy)]
pub(super) struct Rules {
    /// There is power and memory for what nobody asked for.
    may: fn() -> bool,
    /// The user does something.
    busy: fn() -> bool,
    /// The file is read from somewhere else than this computer.
    away: fn(&Path) -> bool,
    /// So many bytes of memory more leave the other programs enough.
    fits: fn(u64) -> bool,
}

impl Default for Rules {
    fn default() -> Self {
        use crate::memory::{moved_away, tight, under_pressure};
        use bae_platform::{disk, memory, power};
        Self {
            may: || {
                *WANTED && !power::on_battery() && !tight() && !under_pressure() && !moved_away()
            },
            busy: bae_gpu::warm_up::user_is_busy,
            away: |path| disk::on_network_volume(path) || disk::only_in_cloud(path),
            fits: |bytes| {
                let reserve = memory::reserve(memory::total_bytes(), 0);
                memory::available_bytes().is_none_or(|free| free > reserve + bytes)
            },
        }
    }
}

struct Job {
    library: Weak<MediaLibrary>,
    gpu: Arc<MediaGpu>,
    /// The nearest first.
    pictures: Vec<Soon>,
    next: AtomicUsize,
    /// [`Ahead::rests`] while it is wanted.
    turn: u64,
}

impl Job {
    /// The library, once the user does nothing. `None`: it is wanted no more.
    fn go_on(&self) -> Option<Arc<MediaLibrary>> {
        loop {
            let library = self.library.upgrade()?;
            if library.ahead.lock().rests != self.turn || !library.may_rest() {
                return None;
            }
            if !(library.rules.busy)() {
                return Some(library);
            }
            drop(library);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn run(&self) {
        bae_gpu::warm_up::lower_priority();
        crate::timing::for_later();
        loop {
            let place = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(soon) = self.pictures.get(place) else {
                return;
            };
            if !self.decode(soon, place) {
                // The others show later than this one.
                self.next.store(self.pictures.len(), Ordering::Relaxed);
                return;
            }
        }
    }

    /// Whether to go on with the next.
    fn decode(&self, soon: &Soon, place: usize) -> bool {
        let Some(library) = self.go_on() else {
            return false;
        };
        if !crate::psd::has(&soon.path) && !library.may_read(&soon.path) {
            return true;
        }
        // (An error comes again with the frame itself.)
        let Ok(file) = library.file(&soon.path, &soon.options) else {
            return true;
        };
        // A movie's first frame needs a decoder: playback opens that when it comes near.
        if file.info.kind != MediaKind::Still {
            return true;
        }
        let request = FrameRequest {
            index: 0,
            downscale: 1,
            ..soon.request
        };
        let key = FrameKey::new(file.id, &request);
        let bytes = file.frame_bytes(&request);
        if !library.cache.later(key, bytes, self.turn, place) {
            return false;
        }
        if library.cache.contains(&key) {
            return true;
        }
        // A large document takes a while to read.
        drop(library);
        let Some(library) = self.go_on() else {
            return false;
        };
        let session = library.session(&file, &soon.path, &soon.options, 0, Pick::Any);
        if let Ok(Some((session, _))) = session {
            let _ = super::decode(&session, &library.cache, key, &request, &self.gpu);
        }
        true
    }
}

impl MediaLibrary {
    /// Whether pictures are decoded before anybody asks for them: there is power and memory
    /// for it.
    pub fn may_rest(&self) -> bool {
        (self.rules.may)()
    }

    /// Tests: whatever power and memory the computer has.
    #[doc(hidden)]
    pub fn rests_anywhere(mut self) -> Self {
        self.rules.may = || true;
        self.rules.fits = |_| true;
        self
    }

    /// Whether the file may be read although nobody asked for it.
    fn may_read(&self, path: &Path) -> bool {
        // (What is read of it, and what is made of that.)
        !(self.rules.away)(path)
            && (path.metadata()).is_ok_and(|file| (self.rules.fits)(2 * file.len()))
    }

    /// `pictures` show soon after the time indicator, the nearest first, if the user plays
    /// from there: the still ones are decoded in the background while nobody does anything.
    /// Until this is called again, somebody plays or exports, or [`Self::forget_ahead`].
    pub fn prepare_at_rest(self: &Arc<Self>, gpu: &Arc<MediaGpu>, pictures: Vec<Soon>) {
        if let Err(error) = self.start_at_rest(gpu, pictures) {
            tracing::warn!("media: no pictures before playback: {error}");
        }
    }

    /// [`Self::prepare_at_rest`], and the thread that does it.
    fn start_at_rest(
        self: &Arc<Self>,
        gpu: &Arc<MediaGpu>,
        pictures: Vec<Soon>,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        let turn = {
            let mut ahead = self.ahead.lock();
            ahead.rests += 1;
            ahead.rests
        };
        let job = Job {
            library: Arc::downgrade(self),
            gpu: gpu.clone(),
            pictures,
            next: AtomicUsize::new(0),
            turn,
        };
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let threads = (cores / 4).clamp(1, 4).min(job.pictures.len());
        std::thread::Builder::new()
            .name("bae-pictures-at-rest".into())
            .spawn(move || {
                let started = Instant::now();
                std::thread::scope(|scope| {
                    for _ in 1..threads {
                        scope.spawn(|| job.run());
                    }
                    job.run();
                });
                let Some(library) = job.library.upgrade() else {
                    return;
                };
                let wanted = library.ahead.lock().rests == turn;
                if wanted {
                    // Those of another place, where these left them room.
                    library.cache.forget_later(turn);
                }
                tracing::debug!(
                    "media: {} pictures looked at for playback in {:.0} ms{}",
                    job.pictures.len(),
                    started.elapsed().as_secs_f64() * 1e3,
                    if wanted { "" } else { ", interrupted" },
                );
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bae_model::psd::{LayerImage, PixelMask};

    /// The layers of Photoshop files of 8, 16 and 32 bits, in files of their own (pictures
    /// are kept in memory for the whole program, by file).
    fn layers(dir: &Path) -> Vec<Soon> {
        let files: [(&str, &[u8], &[u32]); 3] = [
            (
                "8.psd",
                include_bytes!("../../../bae-interop-psd/tests/fixtures/art.psd"),
                &[2, 4],
            ),
            (
                "16.psd",
                include_bytes!("../../../bae-interop-psd/tests/fixtures/ink16.psd"),
                &[37],
            ),
            (
                "32.psb",
                include_bytes!("../../../bae-interop-psd/tests/fixtures/ink32.psb"),
                &[37],
            ),
        ];
        let mut found = Vec::new();
        for (name, bytes, ids) in files {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            for (id, compact) in ids.iter().flat_map(|id| [(id, true), (id, false)]) {
                let layer = LayerImage {
                    key: LayerKey::Id(*id),
                    canvas: compact,
                    mask: PixelMask::AsSaved,
                };
                found.push(Soon {
                    path: path.clone(),
                    options: OpenOptions {
                        psd_layer: Some(layer),
                        ..OpenOptions::default()
                    },
                    request: FrameRequest {
                        compact,
                        ..FrameRequest::new(0)
                    },
                    first: None,
                });
            }
        }
        found
    }

    fn library(rules: Rules) -> Option<(Arc<MediaLibrary>, Arc<MediaGpu>)> {
        let gpu = Arc::new(MediaGpu::new(bae_gpu::testing::shared_context()?));
        let cache = Arc::new(FrameCache::new(1 << 26));
        let mut library = MediaLibrary::new(MediaFormats::builtin(), cache);
        library.rules = rules;
        Some((Arc::new(library), gpu))
    }

    const NOTHING: Rules = Rules {
        may: || true,
        busy: || false,
        away: |_| false,
        fits: |_| true,
    };

    fn there(library: &MediaLibrary, layers: &[Soon]) -> Vec<bool> {
        let there = |s: &Soon| library.is_decoded(&s.path, &s.options, &s.request, Time::ZERO);
        layers.iter().map(there).collect()
    }

    #[test]
    fn they_are_what_is_decoded_when_it_is_asked_for() {
        let _memory = crate::memory::TESTED.lock();
        let Some((library, gpu)) = library(NOTHING) else {
            return;
        };
        let (before, now) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (before, now) = (layers(before.path()), layers(now.path()));
        let rest = library.start_at_rest(&gpu, before.clone()).unwrap();
        rest.join().unwrap();
        assert_eq!(there(&library, &before), [true; 8]);
        assert_eq!(there(&library, &now), [false; 8]);
        let context = bae_gpu::testing::shared_context().unwrap();
        for (before, now) in before.iter().zip(&now) {
            let [before, now] = [before, now].map(|soon| {
                let (options, request) = (&soon.options, &soon.request);
                let frame = library.frame_at(&soon.path, options, request, Time::ZERO, &gpu);
                let frame = frame.unwrap();
                let pixels = bae_gpu::transfer::read_texture(&context, &frame.texture).unwrap();
                (frame.part, frame.alpha, pixels.format, pixels.data)
            });
            assert!(before == now, "{:?} and {:?}", before.0, now.0);
        }
    }

    #[test]
    fn nothing_is_read_that_nobody_may_read() {
        let _memory = crate::memory::TESTED.lock();
        let away = Rules {
            away: |_| true,
            ..NOTHING
        };
        let full = Rules {
            fits: |_| false,
            ..NOTHING
        };
        let no_power = Rules {
            may: || false,
            ..NOTHING
        };
        for (rules, open) in [(away, true), (full, true), (no_power, false)] {
            let Some((library, gpu)) = library(rules) else {
                return;
            };
            let dir = tempfile::tempdir().unwrap();
            let layers = layers(dir.path());
            let rest = || {
                let rest = library.start_at_rest(&gpu, layers.clone()).unwrap();
                rest.join().unwrap();
                there(&library, &layers)
            };
            assert_eq!(rest(), [false; 8]);
            assert!(library.sources.lock().slots.is_empty());
            // A document that is open is in memory: all of its layers are there.
            library
                .source_info(&layers[0].path, &layers[0].options)
                .unwrap();
            assert_eq!(rest(), [open, open, open, open, false, false, false, false]);
        }
    }

    #[test]
    fn the_user_comes_first() {
        let _memory = crate::memory::TESTED.lock();
        static BUSY: AtomicBool = AtomicBool::new(true);
        let rules = Rules {
            busy: || BUSY.load(Ordering::Relaxed),
            ..NOTHING
        };
        let Some((library, gpu)) = library(rules) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let layers = layers(dir.path());
        // The time indicator goes elsewhere meanwhile, or an export begins.
        let ends: [&dyn Fn(); 2] = [&|| library.forget_ahead(), &|| {
            library.prepare_export(&gpu, Vec::new())
        }];
        for end in ends {
            let rest = library.start_at_rest(&gpu, layers.clone()).unwrap();
            end();
            rest.join().unwrap();
        }
        let rest = library.start_at_rest(&gpu, layers.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!rest.is_finished());
        assert_eq!(there(&library, &layers), [false; 8]);
        // It goes on by itself.
        BUSY.store(false, Ordering::Relaxed);
        rest.join().unwrap();
        assert_eq!(there(&library, &layers), [true; 8]);
        // Of no use any more.
        let rest = library.start_at_rest(&gpu, Vec::new()).unwrap();
        rest.join().unwrap();
        assert_eq!(library.cache.stats().frames, 0);
    }
}
