//! Developer tool for checking the native face pipeline on real hardware.
//!
//!   cargo run --example face_check -- discover
//!   cargo run --example face_check -- capture <device> <frames> <out-dir>
//!   cargo run --example face_check -- clahe <in.pgm> <out.pgm>
//!   cargo run --example face_check -- embed <yunet.onnx> <sface.onnx> <aligned-dir> <frame.pgm>...
//!   cargo run --example face_check -- keyring store|read|forget <vault>   (secret on stdin/stdout)
//!   cargo run --example face_check -- enroll|verify <face-dir>   (live camera, models in <face-dir>/models)
//!   cargo run --example face_check -- models <dir>   (download and verify the models only)
use sauron::face::{camera, clahe, keyring, normalize, sface, yunet, Gray};
use std::io::{Read, Write};
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["discover"] => {
            for device in camera::discover() {
                let names: Vec<String> = camera::formats(&device)?
                    .into_iter()
                    .map(camera::fourcc_name)
                    .collect();
                println!("{} ({})", device.display(), names.join(", "));
            }
        }
        ["capture", device, frames, out] => {
            let mut cam = camera::Camera::open(Path::new(device))?;
            println!(
                "{} {}x{}",
                camera::fourcc_name(cam.format),
                cam.width,
                cam.height
            );
            let start = std::time::Instant::now();
            for i in 0..frames.parse::<usize>()? {
                let frame = cam.frame(3000)?;
                frame.write_pgm(&Path::new(out).join(format!("frame-{i:03}.pgm")))?;
                println!(
                    "{:5.2}s frame {i:03} lit={} hazy={}",
                    start.elapsed().as_secs_f32(),
                    frame.is_lit(),
                    frame.is_hazy()
                );
            }
        }
        ["clahe", input, output] => {
            let image = Gray::read_pgm(Path::new(input))?;
            clahe::apply(&image, 2.0, 8, 8).write_pgm(Path::new(output))?;
        }
        ["embed", det, rec, out, frames @ ..] => {
            // Same steps as face unlock; one JSON line per frame.
            let (det, rec) = (std::fs::read(det)?, std::fs::read(rec)?);
            let recognizer = sface::Recognizer::load(&rec)?;
            let mut detectors = std::collections::HashMap::new();
            for path in frames {
                let frame = Gray::read_pgm(Path::new(path))?;
                let size = (frame.width, frame.height);
                if let std::collections::hash_map::Entry::Vacant(e) = detectors.entry(size) {
                    e.insert(yunet::Detector::load(&det, size.0, size.1)?);
                }
                let detector = &detectors[&size];
                let mut via = "original";
                let mut faces = detector.detect(&frame)?;
                if faces.is_empty() {
                    via = "clahe";
                    faces = detector.detect(&clahe::apply(&frame, 2.0, 8, 8))?;
                }
                let name = Path::new(path).file_name().unwrap().to_string_lossy();
                if faces.len() != 1 {
                    println!("{{\"frame\": \"{name}\", \"faces\": {}}}", faces.len());
                    continue;
                }
                let face = &faces[0];
                let aligned = sface::align(&frame, face);
                aligned.write_pgm(&Path::new(out).join(&*name))?;
                let vector = normalize(&recognizer.embed(&aligned)?).ok_or("zero fingerprint")?;
                let mut row: Vec<f32> = face.bbox.to_vec();
                row.extend(face.landmarks.iter().flatten());
                row.push(face.score);
                println!(
                    "{{\"frame\": \"{name}\", \"faces\": 1, \"via\": \"{via}\", \"face\": {row:?}, \"vector\": {vector:?}}}"
                );
            }
        }
        ["models", dir] => {
            let models = sauron::face::models::load(Path::new(dir))?;
            println!(
                "verified: detector {} bytes, recognizer {} bytes",
                models.detector.len(),
                models.recognizer.len()
            );
        }
        ["enroll", dir] => {
            let dir = Path::new(dir);
            // Report when the face check decides the camera is hidden or shown.
            std::thread::spawn(|| {
                let start = std::time::Instant::now();
                let mut hidden = false;
                loop {
                    let now = sauron::face::session::camera_hidden();
                    if now != hidden {
                        hidden = now;
                        let state = if now { "camera hidden" } else { "camera shown" };
                        println!("{:5.1}s {state}", start.elapsed().as_secs_f32());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
            let models = sauron::face::models::load(&dir.join("models"))?;
            let profile = sauron::face::session::enroll(&models)?;
            std::fs::write(
                dir.join("face.npy"),
                sauron::face::npy::encode_vector(&profile),
            )?;
            println!("enrolled");
        }
        ["verify", dir] => {
            let dir = Path::new(dir);
            let models = sauron::face::models::load(&dir.join("models"))?;
            let profile = sauron::face::npy::read_profile(&dir.join("face.npy"))?;
            sauron::face::session::verify(&models, &profile)?;
            println!("matched");
        }
        ["keyring", "store", vault] => {
            let mut secret = zeroize::Zeroizing::new(Vec::new());
            std::io::stdin().read_to_end(&mut secret)?;
            keyring::store(vault, &secret)?;
        }
        ["keyring", "read", vault] => std::io::stdout().write_all(&keyring::read(vault)?)?,
        ["keyring", "forget", vault] => keyring::forget(vault)?,
        _ => return Err("usage: discover | capture | clahe | embed (see source)".into()),
    }
    Ok(())
}
