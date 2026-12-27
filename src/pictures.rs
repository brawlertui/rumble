//! Pictures from files, read in the background and cut to size.
//!
//! A large photograph takes a moment to read, so a small copy can be kept for next time.
use image::{DynamicImage, ImageReader, RgbImage, codecs::jpeg::JpegEncoder, imageops};
use std::{
    collections::{HashMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
};

/// A copy is kept of a picture with more dots than this, about as many as a 1920 by 1080 screen. A
/// smaller one is quick to read as it is, whatever size it is needed at.
const LARGE: u64 = 2_100_000;

/// How many files are read at once. Each can need a hundred megabytes while it is.
const READERS: usize = 2;

type Size = (u32, u32);

#[derive(Default)]
struct Wanted {
    /// The next one to read is last.
    files: Vec<PathBuf>,
    size: Size,
    done: bool,
}

type Shared = Arc<(Mutex<Wanted>, Condvar)>;

/// A file that has been read, or nothing if it couldn't be.
type Ready = (PathBuf, Size, Option<RgbImage>);

pub(crate) struct Pictures {
    wanted: Shared,
    ready: mpsc::Receiver<Ready>,
    /// Has something to read when a picture is ready, so that a wait can end.
    pub(crate) bell: UnixStream,
    size: Size,
    asked: HashSet<PathBuf>,
    all: HashMap<PathBuf, Option<RgbImage>>,
    small: HashMap<(PathBuf, Size), RgbImage>,
}

impl Pictures {
    pub(crate) fn new(kept: Option<PathBuf>) -> std::io::Result<Self> {
        let wanted = Shared::default();
        let (send, ready) = mpsc::channel();
        let (bell, ring) = UnixStream::pair()?;
        bell.set_nonblocking(true)?;
        ring.set_nonblocking(true)?;
        for _ in 0..READERS {
            let (wanted, send, kept) = (wanted.clone(), send.clone(), kept.clone());
            let mut ring = ring.try_clone()?;
            thread::spawn(move || {
                while let Some((file, size)) = next(&wanted) {
                    let picture = read(&file, size, kept.as_deref());
                    if send.send((file, size, picture)).is_err() {
                        return;
                    }
                    // If it is full, there is a ring waiting already.
                    let _ = ring.write(&[1]);
                }
            });
        }
        Ok(Self {
            wanted,
            ready,
            bell,
            size: (0, 0),
            asked: HashSet::new(),
            all: HashMap::new(),
            small: HashMap::new(),
        })
    }

    /// Ask for these at this size, the first one soonest.
    pub(crate) fn want<'a>(&mut self, files: impl Iterator<Item = &'a Path>, size: Size) {
        if self.size != size {
            self.size = size;
            self.asked.clear();
            self.all.clear();
            self.small.clear();
        }
        let mut soonest: Vec<PathBuf> = files
            .filter(|f| !self.all.contains_key(*f))
            .map(Path::to_owned)
            .collect();
        soonest.reverse();
        let mut wanted = self.wanted.0.lock().unwrap();
        // Forget what was asked for before and hasn't been started.
        for file in wanted.files.drain(..) {
            self.asked.remove(&file);
        }
        soonest.retain(|file| self.asked.insert(file.clone()));
        wanted.files = soonest;
        wanted.size = size;
        self.wanted.1.notify_all();
    }

    /// Take in what has been read. Says whether there was anything.
    pub(crate) fn collect(&mut self) -> bool {
        let mut rings = [0; 64];
        while self.bell.read(&mut rings).is_ok_and(|n| n > 0) {}
        let mut any = false;
        while let Ok((file, size, picture)) = self.ready.try_recv() {
            if size == self.size {
                self.all.insert(file, picture);
                any = true;
            }
        }
        any
    }

    /// The picture at this size, if it has been read.
    pub(crate) fn get(&mut self, file: &Path, size: Size) -> Option<&RgbImage> {
        let whole = self.all.get(file)?.as_ref()?;
        if size == self.size {
            return Some(whole);
        }
        let key = (file.to_owned(), size);
        Some(self.small.entry(key).or_insert_with(|| cut(whole, size)))
    }

    /// Whether it is still being read.
    pub(crate) fn waiting(&self, file: &Path) -> bool {
        !self.all.contains_key(file)
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.wanted.0.lock().unwrap().done = true;
        self.wanted.1.notify_all();
    }
}

/// The middle of a picture, made smaller to fill `size`.
fn cut(whole: &RgbImage, size: Size) -> RgbImage {
    let (wide, high) = whole.dimensions();
    let size = (size.0.max(1), size.1.max(1));
    let fits = (high * size.0 / size.1).clamp(1, wide);
    let tall = (wide * size.1 / size.0).clamp(1, high);
    let part = imageops::crop_imm(whole, (wide - fits) / 2, (high - tall) / 2, fits, tall);
    imageops::thumbnail(&*part, size.0, size.1)
}

fn next((wanted, changed): &(Mutex<Wanted>, Condvar)) -> Option<(PathBuf, Size)> {
    let mut wanted = wanted.lock().unwrap();
    loop {
        if wanted.done {
            return None;
        }
        if let Some(file) = wanted.files.pop() {
            return Some((file, wanted.size));
        }
        wanted = changed.wait(wanted).unwrap();
    }
}

/// Read a file and cut it to fill `size`, or take the copy kept from last time.
fn read(file: &Path, size: Size, kept: Option<&Path>) -> Option<RgbImage> {
    let copy = kept.and_then(|folder| Some(folder.join(name(file, size)?)));
    if let Some(copy) = &copy
        && let Ok(picture) = image::open(copy)
        && (picture.width(), picture.height()) == size
    {
        return Some(picture.into_rgb8());
    }
    let whole = open(file)?.into_rgb8();
    let picture = cut(&whole, size);
    if let Some(copy) = copy.filter(|_| large(whole.dimensions())) {
        // Only to save time, so it doesn't matter if it can't be kept.
        let _ = keep(&copy, &picture);
    }
    Some(picture)
}

fn large(whole: Size) -> bool {
    u64::from(whole.0) * u64::from(whole.1) > LARGE
}

/// Make the copy that `read` would keep, unless there is one.
pub(crate) fn prepare(file: &Path, size: Size, kept: &Path) {
    let Some(copy) = name(file, size).map(|name| kept.join(name)) else {
        return;
    };
    // Its size is at the start of the file, so this is quick.
    let whole = reader(file).and_then(|file| file.into_dimensions().ok());
    if !copy.exists()
        && whole.is_some_and(large)
        && let Some(picture) = open(file)
    {
        // It can still be made when it is needed.
        let _ = keep(&copy, &cut(&picture.into_rgb8(), size));
    }
}

/// What is in the file counts, and not what its name ends with.
fn reader(file: &Path) -> Option<ImageReader<BufReader<fs::File>>> {
    ImageReader::open(file).ok()?.with_guessed_format().ok()
}

fn open(file: &Path) -> Option<DynamicImage> {
    reader(file)?.decode().ok()
}

/// A name that changes when the file does.
fn name(file: &Path, size: Size) -> Option<String> {
    let facts = fs::metadata(file).ok()?;
    let mut hash = DefaultHasher::new();
    (file, facts.modified().ok()?, facts.len(), size).hash(&mut hash);
    Some(format!("{:016x}.jpg", hash.finish()))
}

fn keep(copy: &Path, picture: &RgbImage) -> Option<()> {
    fs::create_dir_all(copy.parent()?).ok()?;
    // Beside it and then moved, so that half a picture is never read.
    let part = copy.with_extension(format!("{}.part", std::process::id()));
    let mut file = fs::File::create(&part).ok()?;
    let written = JpegEncoder::new_with_quality(&mut file, 90).encode_image(picture);
    if written.is_err() || fs::rename(&part, copy).is_err() {
        let _ = fs::remove_file(&part);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("rumble-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn wait(pictures: &mut Pictures, file: &Path) {
        let start = Instant::now();
        while pictures.waiting(file) {
            assert!(start.elapsed() < Duration::from_secs(20), "{file:?}");
            pictures.collect();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_picture_is_cut_to_size_and_a_copy_is_kept() {
        let folder = folder("pictures");
        let (red, broken) = (folder.join("red.png"), folder.join("broken.png"));
        RgbImage::from_pixel(2400, 900, image::Rgb([200, 0, 0]))
            .save(&red)
            .unwrap();
        fs::write(&broken, "not a picture").unwrap();
        let kept = folder.join("kept");
        for _ in 0..2 {
            let mut pictures = Pictures::new(Some(kept.clone())).unwrap();
            pictures.want([&*red, &*broken].into_iter(), (64, 36));
            wait(&mut pictures, &red);
            wait(&mut pictures, &broken);
            assert!(pictures.get(&broken, (64, 36)).is_none());
            let whole = pictures.get(&red, (64, 36)).unwrap();
            assert_eq!(whole.dimensions(), (64, 36));
            // A copy kept as a JPEG is very slightly different.
            assert!(whole.get_pixel(32, 18)[0].abs_diff(200) < 5);
            assert_eq!(pictures.get(&red, (32, 18)).unwrap().dimensions(), (32, 18));
            assert_eq!(fs::read_dir(&kept).unwrap().count(), 1);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_copy_made_ahead_is_the_one_used_and_is_made_once() {
        let folder = folder("ahead");
        let (red, kept) = (folder.join("red.png"), folder.join("kept"));
        RgbImage::from_pixel(2400, 900, image::Rgb([200, 0, 0]))
            .save(&red)
            .unwrap();
        prepare(&folder.join("nothing.png"), (64, 36), &kept);
        assert!(!kept.exists());
        prepare(&red, (64, 36), &kept);
        let copy = kept.join(name(&red, (64, 36)).unwrap());
        // Put another in its place, to see which is used.
        RgbImage::from_pixel(64, 36, image::Rgb([0, 0, 200]))
            .save(&copy)
            .unwrap();
        prepare(&red, (64, 36), &kept);
        let used = read(&red, (64, 36), Some(&kept)).unwrap();
        assert!(used.get_pixel(32, 18)[2] > 190);
        assert_eq!(fs::read_dir(&kept).unwrap().count(), 1);

        // One that is small already needs no copy.
        let small = folder.join("small.png");
        RgbImage::new(1536, 950).save(&small).unwrap();
        prepare(&small, (64, 36), &kept);
        assert_eq!(
            read(&small, (64, 36), Some(&kept)).unwrap().dimensions(),
            (64, 36)
        );
        assert_eq!(fs::read_dir(&kept).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_slice_is_the_middle_and_is_not_squashed() {
        let mut wide = RgbImage::new(90, 40);
        for (x, _, dot) in wide.enumerate_pixels_mut() {
            dot.0 = if (40..50).contains(&x) {
                [255; 3]
            } else {
                [0; 3]
            };
        }
        let slice = cut(&wide, (5, 20));
        assert_eq!(slice.dimensions(), (5, 20));
        assert!(slice.pixels().all(|dot| dot.0 == [255; 3]));
        assert_eq!(cut(&wide, (0, 0)).dimensions(), (1, 1));
    }
}
