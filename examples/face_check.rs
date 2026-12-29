//! Developer tool for checking the native face pipeline on real hardware.
//!
//!   cargo run --example face_check -- discover
//!   cargo run --example face_check -- formats   (every video device, colour ones too)
//!   cargo run --example face_check -- color     (read the colour webcam; saves nothing)
//!   cargo run --example face_check -- compact <in.onnx> <out.onnx>   (16-bit weights; prints SHA-256 and size)
//!   cargo run --example face_check -- capture <device> <frames> <out-dir>
//!   cargo run --example face_check -- clahe <in.pgm> <out.pgm>
//!   cargo run --example face_check -- embed <yunet.onnx> <sface.onnx> <aligned-dir> <frame.pgm>...
//!   cargo run --example face_check -- keyring store|read|forget|reset <vault>   (secret on stdin/stdout)
//!   cargo run --example face_check -- keyring reset-login   (sets a locked login keyring aside; folder password on stdin)
//!   cargo run --example face_check -- keyring locked   (whether the login keyring is; never asks)
//!   cargo run --example face_check -- saved enroll|swap|drop|learn|older|check|watch   (the saved-face
//!                                       check, for this HOME; only in tests/manual/face_change_private_session.sh)
//!   cargo run --example face_check -- enroll|verify <dir>   (live camera, models in <dir>/models,
//!                                       profile saved as <dir>/test-profile.npy)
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
        ["formats"] => {
            // Every video device and its formats, colour cameras included.
            for i in 0..16 {
                let device = std::path::PathBuf::from(format!("/dev/video{i}"));
                if let Ok(codes) = camera::formats(&device) {
                    let names: Vec<String> = codes.into_iter().map(camera::fourcc_name).collect();
                    println!("{} ({})", device.display(), names.join(", "));
                }
            }
        }
        ["compact", input, output] => {
            // The 16-bit-weight form Sauron keeps on disk; prints what to pin.
            let small = sauron::face::compact::halve(&std::fs::read(input)?)?;
            std::fs::write(output, &small)?;
            use sha2::Digest;
            println!("{}\t{}", hex(&sha2::Sha256::digest(&small)), small.len());
        }
        ["color"] => {
            // Open the colour webcam shown while enrolling; nothing is saved.
            let infrared = camera::discover().into_iter().next();
            let device = camera::discover_color(infrared.as_deref()).ok_or("no colour camera")?;
            let mut cam = camera::Camera::open_color(&device)?;
            let start = std::time::Instant::now();
            for i in 0..30 {
                let image = cam.color_frame(3000)?;
                if i % 10 == 9 {
                    let n = (image.width * image.height) as f64;
                    let mean = [0, 1, 2].map(|c| {
                        image
                            .data
                            .iter()
                            .skip(c)
                            .step_by(3)
                            .map(|&v| v as f64)
                            .sum::<f64>()
                            / n
                    });
                    println!(
                        "{} {}x{} frame {} at {:.1}s, mean RGB {:.0?}",
                        device.display(),
                        image.width,
                        image.height,
                        i + 1,
                        start.elapsed().as_secs_f32(),
                        mean
                    );
                }
            }
        }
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
        ["saved", job] => saved_face(job)?,
        ["models", dir] => {
            let models = sauron::face::models::load(Path::new(dir), sauron::face::Engine::NEWEST)?;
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
                let mut said = String::new();
                loop {
                    let now = sauron::face::session::camera_hidden();
                    if now != hidden {
                        hidden = now;
                        let state = if now { "camera hidden" } else { "camera shown" };
                        println!("{:5.1}s {state}", start.elapsed().as_secs_f32());
                    }
                    // The guided enrollment's progress, to tune the pose scale.
                    if let Some(view) = sauron::face::session::enroll_view() {
                        let p = &view.progress;
                        let pose = p
                            .pose
                            .map(|q| format!("x {:+.2} y {:+.2}", q.x, q.y))
                            .unwrap_or_else(|| "no face".into());
                        let lit = p.lit.iter().filter(|&&l| l).count();
                        let line = format!(
                            "straight {:.0}%  {pose}  {lit}/{} ticks  {}",
                            p.straight * 100.,
                            p.lit.len(),
                            p.hint.unwrap_or("")
                        );
                        if line != said {
                            println!("{:5.1}s {line}", start.elapsed().as_secs_f32());
                            said = line;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
            let models =
                sauron::face::models::load(&dir.join("models"), sauron::face::Engine::NEWEST)?;
            let profile = sauron::face::session::enroll(&models)?;
            // Not face.npy: Sauron would take that for an old profile to import.
            std::fs::write(dir.join("test-profile.npy"), profile.encode())?;
            println!(
                "enrolled: {} fingerprints ({:?})",
                profile.data.len() / profile.engine.width(),
                profile.engine
            );
        }
        ["verify", dir] => {
            let dir = Path::new(dir);
            let bytes = std::fs::read(dir.join("test-profile.npy"))
                .map_err(|_| "Run enroll once before verifying.")?;
            let profile =
                sauron::face::Profile::decode(&bytes).ok_or("Invalid test-profile.npy")?;
            let models = sauron::face::models::load(&dir.join("models"), profile.engine)?;
            let reference = sauron::face::Reference::enrolled(profile);
            sauron::face::session::verify(&models, &reference).map_err(|e| e.message)?;
            println!("matched");
        }
        ["keyring", "store", vault] => {
            let mut secret = zeroize::Zeroizing::new(Vec::new());
            std::io::stdin().read_to_end(&mut secret)?;
            keyring::store(vault, &secret)?;
        }
        ["keyring", "read", vault] => std::io::stdout().write_all(&keyring::read(vault)?)?,
        ["keyring", "forget", vault] => keyring::forget(vault)?,
        ["keyring", "reset", vault] => keyring::reset(&[(*vault).to_string()])?,
        ["keyring", "reset-login"] => {
            // The folder password on stdin, when folders are set up here.
            let mut pass = String::new();
            std::io::stdin().read_line(&mut pass)?;
            let p = sauron::config::AppPaths::from_env()?;
            let aside = sauron::vault::face::reset_login_keyring(&p, pass.trim_end())?;
            println!("{}", aside.display());
        }
        ["keyring", "locked"] => println!("{}", keyring::login_locked()),
        _ => return Err("usage: discover | capture | clahe | embed (see source)".into()),
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The saved face, without a camera: made-up profiles, for the script that
/// runs this in a private session with a throwaway home and keyring.
fn saved_face(job: &str) -> Result<(), Box<dyn std::error::Error>> {
    use sauron::{audit::AuditLogger, config::AppPaths, face::Engine, vault};
    use sha2::{Digest, Sha256};
    if std::env::var_os("SAURON_PRIVATE_SESSION").is_none() {
        return Err("only for a private session: this overwrites the saved face".into());
    }
    let p = AppPaths::from_env()?;
    let key = p.vault_dir.to_str().ok_or("vault path")?;
    let face = |at: usize| {
        let mut data = vec![0f32; Engine::NEWEST.width()];
        data[at] = 1.;
        let engine = Engine::NEWEST;
        let learned = Some(0);
        let profile = sauron::face::Profile { engine, data };
        sauron::face::Record { profile, learned }.encode()
    };
    let print = |bytes: &[u8]| hex(&Sha256::digest(bytes));
    // No folders are encrypted here, so their key files are none.
    let value = |faces: &[&[u8]]| {
        let faces: Vec<String> = faces.iter().map(|f| print(f)).collect();
        format!("v2 {} {}\nsecret", faces.join(","), print(b""))
    };
    let (mine, learned) = (face(0), face(1));
    match job {
        "enroll" => {
            keyring::store_profile(key, &mine)?;
            keyring::store(key, value(&[&mine]).as_bytes())?;
            std::fs::create_dir_all(&p.face_dir)?;
            std::fs::write(p.face_dir.join("enrolled"), Engine::NEWEST.tag())?;
        }
        // The writes of learning a look, in its order, there and back.
        "learn" => {
            for (from, to) in [(&mine, &learned), (&learned, &mine)] {
                keyring::store(key, value(&[from, to]).as_bytes())?;
                keyring::store_profile(key, to)?;
                keyring::store(key, value(&[to]).as_bytes())?;
            }
        }
        "older" => {
            let both = print(&Sha256::digest(&mine));
            keyring::store(key, format!("{both}\nsecret").as_bytes())?;
        }
        "swap" => keyring::store_profile(key, &face(9))?,
        "drop" => keyring::forget_profile(key)?,
        "check" => {
            let log = AuditLogger::new(p.audit_log.clone());
            let start = std::time::Instant::now();
            let found = vault::face::check_now(&p, Some(&log));
            eprintln!("{:.0?}", start.elapsed());
            println!("{found:?}");
        }
        "watch" => {
            let mut watch = vault::face::Watch::new(&p);
            loop {
                if watch.wait(std::time::Duration::from_secs(5)) {
                    println!("written");
                }
            }
        }
        _ => return Err("unknown job".into()),
    }
    Ok(())
}
