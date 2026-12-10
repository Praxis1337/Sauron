//! Accuracy test: how well do SFace (today's model) and InsightFace's
//! ArcFace models tell the enrolled person apart from everyone else, on
//! pictures from this computer's infrared camera?
//!
//! 1. Capture labelled pictures (lit infrared frames only):
//!    cargo run --release --example face_eval -- capture <frames>/<person>/enroll 150
//!    cargo run --release --example face_eval -- capture <frames>/<person>/probe 150
//!    `enroll`: look straight, then roll your head around (as when enrolling).
//!    `probe`: use the computer normally (look at the screen, the keyboard,
//!    lean back), best on another day or under other light. People who only
//!    have `probe` pictures are used only as strangers.
//!    Any other folder is an attack on that person's enrollment, scored
//!    with the real unlock rules: e.g. `<person>/photo` (a printed photo of
//!    them held to the camera) or `<person>/screen` (their face on a phone).
//! 2. Score:
//!    cargo run --release --example face_eval -- score <sauron-models> <insightface-dir> <frames>
//!    `<sauron-models>` holds YuNet and SFace (`~/.local/share/sauron-face/models`);
//!    `<insightface-dir>` holds `buffalo_s/` (det_500m, w600k_mbf) and
//!    `buffalo_l/` (w600k_r50).
//!
//!   face_eval embed <insightface-dir> <image.pgm>   (prints SCRFD faces and
//!   ArcFace-mbf fingerprints, to check against InsightFace's own Python)
use sauron::face::{
    arcface, camera, normalize, scrfd, session, sface, similarity, yunet, Engine, Gray,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Sauron's own SCRFD detector, for pictures of `width` x `height`.
fn scrfd_at(path: &Path, width: usize, height: usize) -> Res<scrfd::Detector> {
    Ok(scrfd::Detector::load(&fs::read(path)?, width, height)?)
}

/// Sauron's own ArcFace recogniser, fingerprinting a face in `frame`.
struct ArcFace(arcface::Recognizer);

impl ArcFace {
    fn load(path: &Path) -> Res<Self> {
        Ok(Self(arcface::Recognizer::load(&fs::read(path)?)?))
    }

    fn embed(&self, frame: &Gray, face: &yunet::Face) -> Res<Option<Vec<f32>>> {
        Ok(normalize(&self.0.embed(&sface::align(frame, face))?))
    }
}

/// The single face in a picture, if exactly one.
fn only(faces: Vec<yunet::Face>) -> Option<yunet::Face> {
    (faces.len() == 1).then(|| faces.into_iter().next().unwrap())
}

const MODELS: [&str; 3] = ["SFace (now)", "ArcFace mbf", "ArcFace r50"];

/// One picture's fingerprint from each model (`None` where no single face).
fn fingerprints(
    yunet: &yunet::Detector,
    sface: &sface::Recognizer,
    scrfd: &scrfd::Detector,
    mbf: &ArcFace,
    r50: &ArcFace,
    frame: &Gray,
) -> Res<[Option<Vec<f32>>; 3]> {
    let now = session::fingerprint(yunet, sface, frame).ok().flatten();
    let (a, b) = match only(scrfd.detect(frame)?) {
        Some(face) => (mbf.embed(frame, &face)?, r50.embed(frame, &face)?),
        None => (None, None),
    };
    Ok([now, a, b])
}

fn pgms(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "pgm"))
        .collect();
    files.sort();
    files
}

fn percentile(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return f32::NAN;
    }
    sorted[((sorted.len() - 1) as f32 * q).round() as usize]
}

/// Share of `scores` below `threshold`.
fn below(scores: &[f32], threshold: f32) -> f32 {
    if scores.is_empty() {
        return f32::NAN;
    }
    scores.iter().filter(|&&s| s < threshold).count() as f32 / scores.len() as f32
}

/// Best similarity to any of the templates.
fn best(templates: &[Vec<f32>], v: &[f32]) -> f32 {
    templates
        .iter()
        .map(|t| similarity(t, v))
        .fold(f32::NEG_INFINITY, f32::max)
}

#[derive(Default)]
struct Person {
    enroll: [Vec<Vec<f32>>; 3],
    /// Probe fingerprints in capture order (`None`: no face found).
    probe: [Vec<Option<Vec<f32>>>; 3],
    /// Attacks on this person's enrollment, by folder name (any folder
    /// besides enroll/ and probe/, e.g. photo/ or screen/), in capture order.
    attacks: BTreeMap<String, [Vec<Option<Vec<f32>>>; 3]>,
}

/// The unlock rules a model is used with: threshold, and the score at which
/// one picture is enough (else three in a row). `None` for ArcFace mbf,
/// which Sauron doesn't use.
fn rules(model: usize) -> Option<(f32, Option<f32>)> {
    match model {
        0 => Some((Engine::SFace.threshold(), Engine::SFace.strong())),
        2 => Some((Engine::ArcFace.threshold(), Engine::ArcFace.strong())),
        _ => None,
    }
}

/// Whether a run of pictures (in capture order) would unlock under `rules`.
fn unlocks(scores: &[Option<f32>], (threshold, strong): (f32, Option<f32>)) -> bool {
    scores
        .iter()
        .flatten()
        .any(|&s| strong.is_some_and(|strong| s >= strong))
        || scores
            .windows(3)
            .any(|w| w.iter().all(|s| s.is_some_and(|s| s >= threshold)))
}

fn score(sauron_models: &Path, insightface: &Path, root: &Path) -> Res<()> {
    let people: Vec<(String, PathBuf)> = {
        let mut p: Vec<_> = fs::read_dir(root)?
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .collect();
        p.sort();
        p
    };
    let first = people
        .iter()
        .flat_map(|(_, dir)| [dir.join("enroll"), dir.join("probe")])
        .flat_map(|d| pgms(&d))
        .next()
        .ok_or("no .pgm pictures under <frames>/<person>/{enroll,probe}")?;
    let sample = Gray::read_pgm(&first)?;
    let (w, h) = (sample.width, sample.height);
    println!("Loading models for {w}x{h} pictures…");
    let models = sauron::face::models::load(sauron_models, sauron::face::Engine::SFace)?;
    let yunet = yunet::Detector::load(&models.detector, w, h)?;
    let sface = sface::Recognizer::load(&models.recognizer)?;
    let scrfd = scrfd_at(&insightface.join("buffalo_s/det_500m.onnx"), w, h)?;
    let mbf = ArcFace::load(&insightface.join("buffalo_s/w600k_mbf.onnx"))?;
    let r50 = ArcFace::load(&insightface.join("buffalo_l/w600k_r50.onnx"))?;

    let mut data: BTreeMap<String, Person> = BTreeMap::new();
    let mut found = [[0usize; 2]; 3];
    let mut total = [0usize; 2];
    for (name, dir) in &people {
        let person = data.entry(name.clone()).or_default();
        for (part, sub) in ["enroll", "probe"].into_iter().enumerate() {
            let files = pgms(&dir.join(sub));
            if !files.is_empty() {
                println!("  {name}/{sub}: {} pictures", files.len());
            }
            for file in files {
                let frame = Gray::read_pgm(&file)?;
                if (frame.width, frame.height) != (w, h) {
                    return Err(format!("{} is not {w}x{h}", file.display()).into());
                }
                total[part] += 1;
                for (m, v) in fingerprints(&yunet, &sface, &scrfd, &mbf, &r50, &frame)?
                    .into_iter()
                    .enumerate()
                {
                    found[m][part] += usize::from(v.is_some());
                    if part == 0 {
                        person.enroll[m].extend(v);
                    } else {
                        person.probe[m].push(v);
                    }
                }
            }
        }
        let mut others: Vec<PathBuf> = fs::read_dir(dir)?
            .flatten()
            .map(|e| e.path())
            .filter(|d| d.is_dir() && !["enroll", "probe"].iter().any(|n| d.ends_with(n)))
            .collect();
        others.sort();
        for sub in others {
            let label = sub.file_name().unwrap().to_string_lossy().into_owned();
            let files = pgms(&sub);
            println!("  {name}/{label}: {} pictures (attack)", files.len());
            let set = person.attacks.entry(label).or_default();
            for file in files {
                let frame = Gray::read_pgm(&file)?;
                if (frame.width, frame.height) != (w, h) {
                    return Err(format!("{} is not {w}x{h}", file.display()).into());
                }
                for (m, v) in fingerprints(&yunet, &sface, &scrfd, &mbf, &r50, &frame)?
                    .into_iter()
                    .enumerate()
                {
                    set[m].push(v);
                }
            }
        }
    }
    let enrolled: Vec<&String> = data
        .iter()
        .filter(|(_, p)| !p.enroll[0].is_empty() || !p.enroll[1].is_empty())
        .map(|(n, _)| n)
        .collect();
    if enrolled.is_empty() {
        return Err("nobody has enroll/ pictures".into());
    }
    let strangers = data.len() - 1;
    println!(
        "\n{} enrolled, {} people in all. A genuine score is a person's probe picture against their own enrollment;",
        enrolled.len(),
        data.len()
    );
    println!(
        "an impostor score is someone else's probe picture against it. Higher is a closer match.\n"
    );
    if strangers == 0 {
        println!("Only one person: no impostor scores, so no fair threshold. Add a friend's probe/ pictures.\n");
    }

    for (m, model) in MODELS.iter().enumerate() {
        let mut genuine_multi = Vec::new();
        let mut genuine_mean = Vec::new();
        let mut impostor = Vec::new();
        // Runs of probe pictures in a row, for the 3-in-a-row unlock rule.
        let mut runs: Vec<Vec<Option<f32>>> = Vec::new();
        for name in &enrolled {
            let templates = &data[*name].enroll[m];
            if templates.is_empty() {
                continue;
            }
            let mean = sauron::face::template(templates).unwrap();
            for (other, person) in &data {
                let scores: Vec<Option<f32>> = person.probe[m]
                    .iter()
                    .map(|v| v.as_ref().map(|v| best(templates, v)))
                    .collect();
                if other == *name {
                    genuine_multi.extend(scores.iter().flatten());
                    genuine_mean.extend(
                        person.probe[m]
                            .iter()
                            .flatten()
                            .map(|v| similarity(&mean, v)),
                    );
                    runs.push(scores);
                } else {
                    impostor.extend(scores.iter().flatten());
                }
            }
        }
        for list in [&mut genuine_multi, &mut genuine_mean, &mut impostor] {
            list.sort_by(f32::total_cmp);
        }
        println!(
            "── {model} ──  faces found: enroll {}/{}, probe {}/{}",
            found[m][0], total[0], found[m][1], total[1]
        );
        println!(
            "  genuine, all angles kept : worst {:.3}  5% {:.3}  median {:.3}   ({} scores)",
            percentile(&genuine_multi, 0.),
            percentile(&genuine_multi, 0.05),
            percentile(&genuine_multi, 0.5),
            genuine_multi.len()
        );
        println!(
            "  genuine, one mean profile: worst {:.3}  5% {:.3}  median {:.3}",
            percentile(&genuine_mean, 0.),
            percentile(&genuine_mean, 0.05),
            percentile(&genuine_mean, 0.5)
        );
        if impostor.is_empty() {
            println!();
            continue;
        }
        let highest = *impostor.last().unwrap();
        println!(
            "  impostor                 : best {highest:.3}  99% {:.3}  median {:.3}   ({} scores)",
            percentile(&impostor, 0.99),
            percentile(&impostor, 0.5),
            impostor.len()
        );
        // A threshold just above every stranger seen, and what it costs the owner.
        let threshold = highest + 0.05;
        let unlocked = runs
            .iter()
            .flat_map(|run| run.windows(3))
            .filter(|w| w.iter().all(|s| s.is_some_and(|s| s >= threshold)))
            .count();
        let windows: usize = runs.iter().map(|r| r.len().saturating_sub(2)).sum();
        println!(
            "  threshold {threshold:.3} (best stranger + 0.05): owner pictures refused {:.1}% (one mean profile: {:.1}%), 3-in-a-row unlock windows passing {:.1}%",
            below(&genuine_multi, threshold) * 100.,
            below(&genuine_mean, threshold) * 100.,
            if windows == 0 { f32::NAN } else { unlocked as f32 / windows as f32 * 100. }
        );
        println!(
            "  margin between owner's worst 5% and best stranger: {:+.3}\n",
            percentile(&genuine_multi, 0.05) - highest
        );
    }
    attack_report(&data);
    Ok(())
}

/// Each attack set against its person's enrollment, under the real rules.
fn attack_report(data: &BTreeMap<String, Person>) {
    for (name, person) in data {
        for (label, sets) in &person.attacks {
            println!("── Attack: {name}/{label} against {name}/enroll ──");
            for (m, model) in MODELS.iter().enumerate() {
                let templates = &person.enroll[m];
                if templates.is_empty() {
                    println!("  {model:12}: no enrollment");
                    continue;
                }
                let scores: Vec<Option<f32>> = sets[m]
                    .iter()
                    .map(|v| v.as_ref().map(|v| best(templates, v)))
                    .collect();
                let mut found: Vec<f32> = scores.iter().flatten().copied().collect();
                found.sort_by(f32::total_cmp);
                let verdict = match rules(m) {
                    _ if found.is_empty() => "no face seen: BLOCKED".to_string(),
                    Some(r) => {
                        let over = found.iter().filter(|&&s| s >= r.0).count();
                        format!(
                            "{over} over the {:.2} threshold: {}",
                            r.0,
                            if unlocks(&scores, r) {
                                "GETS IN"
                            } else {
                                "BLOCKED"
                            }
                        )
                    }
                    None => "(not used by Sauron)".to_string(),
                };
                println!(
                    "  {model:12}: face in {}/{}  best {:.3}  median {:.3}  {verdict}",
                    found.len(),
                    scores.len(),
                    found.last().copied().unwrap_or(f32::NAN),
                    percentile(&found, 0.5),
                );
            }
            println!();
        }
    }
}

fn capture(out: &Path, count: usize) -> Res<()> {
    let device = camera::discover()
        .into_iter()
        .next()
        .ok_or("no infrared camera found")?;
    fs::create_dir_all(out)?;
    let mut cam = camera::Camera::open(&device)?;
    println!(
        "{} at {}x{}: saving {count} lit pictures, about 4 a second",
        device.display(),
        cam.width,
        cam.height
    );
    let start = Instant::now();
    let mut last = None::<Instant>;
    let mut saved = 0;
    let offset = pgms(out).len();
    while saved < count {
        let frame = cam.frame(3000)?;
        if !frame.is_lit() || last.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            continue;
        }
        last = Some(Instant::now());
        frame.write_pgm(&out.join(format!("frame-{:04}.pgm", offset + saved)))?;
        saved += 1;
        if saved % 20 == 0 || saved == count {
            println!("{:5.1}s {saved}/{count}", start.elapsed().as_secs_f32());
        }
    }
    Ok(())
}

fn embed(insightface: &Path, image: &Path) -> Res<()> {
    let frame = Gray::read_pgm(image)?;
    let scrfd = scrfd_at(
        &insightface.join("buffalo_s/det_500m.onnx"),
        frame.width,
        frame.height,
    )?;
    let mbf = ArcFace::load(&insightface.join("buffalo_s/w600k_mbf.onnx"))?;
    for face in scrfd.detect(&frame)? {
        let v = mbf.embed(&frame, &face)?.unwrap_or_default();
        println!(
            "{{\"bbox\": {:?}, \"score\": {}, \"landmarks\": {:?}, \"vector\": {:?}}}",
            face.bbox, face.score, face.landmarks, v
        );
    }
    Ok(())
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["capture", out, count] => capture(Path::new(out), count.parse()?),
        ["score", models, insightface, frames] => {
            score(Path::new(models), Path::new(insightface), Path::new(frames))
        }
        ["embed", insightface, image] => embed(Path::new(insightface), Path::new(image)),
        _ => Err("usage: capture <dir> <count> | score <sauron-models> <insightface-dir> <frames> | embed <insightface-dir> <image.pgm> (see source)".into()),
    }
}
