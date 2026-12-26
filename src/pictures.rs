//! Pictures from files, read in the background and cut to size.
//!
//! A large photograph takes a moment to read, so a small copy can be kept for next time.
use crate::Canvas;
use image::{DynamicImage, RgbImage, codecs::jpeg::JpegEncoder, imageops::FilterType};
use std::{
    collections::{HashMap, HashSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
};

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
        Some(
            self.small
                .entry(key)
                .or_insert_with(|| image::imageops::thumbnail(whole, size.0.max(1), size.1.max(1))),
        )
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
    let picture = open(file)?
        .resize_to_fill(size.0.max(1), size.1.max(1), FilterType::Triangle)
        .into_rgb8();
    if let Some(copy) = copy {
        // Only to save time, so it doesn't matter if it can't be kept.
        let _ = keep(&copy, &picture);
    }
    Some(picture)
}

/// What is in the file counts, and not what its name ends with.
fn open(file: &Path) -> Option<DynamicImage> {
    let reader = image::ImageReader::open(file).ok()?;
    reader.with_guessed_format().ok()?.decode().ok()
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

impl Canvas<'_> {
    /// Draw a picture with its top left corner here. `dim` is from 0, as it is, to 1, all `shade`.
    pub(crate) fn picture(&mut self, x: i32, y: i32, picture: &RgbImage, shade: [u8; 3], dim: f32) {
        let dim = (dim.clamp(0., 1.) * 256.) as u32;
        let shade = shade.map(|c| u32::from(c) * dim);
        let wide = picture.width() as i32;
        let from = (-x).clamp(0, wide);
        let to = (self.width as i32 - x).clamp(from, wide);
        if from == to {
            return;
        }
        for (row, line) in picture.as_raw().chunks_exact(wide as usize * 3).enumerate() {
            let y = y + row as i32;
            if y < 0 || y >= self.height as i32 {
                continue;
            }
            let start = (y as usize * self.width as usize + (x + from) as usize) * 4;
            let line = &line[from as usize * 3..to as usize * 3];
            let dots = self.bytes[start..].as_chunks_mut::<4>().0.iter_mut();
            for (dot, new) in dots.zip(line.as_chunks::<3>().0) {
                let c = |i: usize| ((u32::from(new[i]) * (256 - dim) + shade[i]) >> 8) as u8;
                dot.copy_from_slice(&[c(2), c(1), c(0), 255]);
            }
        }
    }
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
        RgbImage::from_pixel(300, 100, image::Rgb([200, 0, 0]))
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
    fn one_partly_off_the_screen_is_cut_off() {
        let white = RgbImage::from_pixel(4, 4, image::Rgb([255; 3]));
        for (x, y, shown) in [(0, 0, 16), (-2, -1, 6), (4, 3, 4), (9, 0, 0), (-9, 0, 0)] {
            let mut bytes = vec![0; 6 * 5 * 4];
            let mut to = Canvas {
                bytes: &mut bytes,
                width: 6,
                height: 5,
            };
            to.picture(x, y, &white, [0; 3], 0.);
            let lit = bytes.chunks(4).filter(|d| d[3] == 255).count();
            assert_eq!(lit, shown, "at {x}, {y}");
        }
    }
}
