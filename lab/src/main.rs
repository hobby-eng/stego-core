//! stego-lab writes and checks the files of the detectability measurements through stego-core
//! itself, so that what is measured is what the program writes. Its commands (`write`, `read`,
//! `selection`, `code`, `admit`) are described by `stego-lab help` (help.rs) and the crate's docs/API.md. No
//! secret passes through it (synthetic messages, keys from seeds), so it isolates nothing; it reads
//! and writes only the files named on its command line and opens no network connection.

mod help;
mod json;

use json::{Object, number, numbers, string};
use std::process::ExitCode;
use std::time::Instant;
use stego_core::algorithm::stc::{HEIGHT, SEGMENT_BITS};
use stego_core::research::{
    CodeBench, Measurement, PROTOCOL, Plan, RecordStats, WHOLE_LAYER, read_back, selection_channel,
    write,
};
use stego_core::{Cover, Notice, Settings, StegoError, inspect};

/// Why the tool stopped.
#[derive(Debug)]
enum Failure {
    /// A wrong command line; the text says what is expected.
    Usage(String),
    /// stego-core refused the job.
    Refused(StegoError),
    /// A file could not be read or written.
    File(String, std::io::Error),
}

impl From<StegoError> for Failure {
    fn from(error: StegoError) -> Self {
        Self::Refused(error)
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(text) => f.write_str(text),
            Self::Refused(error) => write!(f, "{error}"),
            Self::File(path, error) => write!(f, "{path}: {error}"),
        }
    }
}

impl std::error::Error for Failure {}

impl Failure {
    /// The exit code that tells the kinds apart.
    const fn code(&self) -> u8 {
        match self {
            Self::File(..) => 1,
            Self::Usage(_) => 2,
            Self::Refused(_) => 3,
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(failure) => {
            // A refusal is a result of the measurement, so it goes where the results go.
            if matches!(failure, Failure::Refused(_)) {
                let line = Object::default().text("error", &failure.to_string());
                println!("{}", line.finish());
            } else {
                eprintln!("stego-lab: {failure}");
            }
            ExitCode::from(failure.code())
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, Failure> {
    match args.first().map(String::as_str) {
        Some("write") => command_write(&args[1..]),
        Some("read") => command_read(&args[1..]),
        Some("selection") => command_selection(&args[1..]),
        Some("code") => command_code(&args[1..]),
        Some("admit") => command_admit(&args[1..]),
        Some("help" | "--help") => {
            print!("{}", help::text());
            Ok(ExitCode::SUCCESS)
        }
        Some("--version") => {
            println!("stego-lab {}", env!("CARGO_PKG_VERSION"));
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(Failure::Usage(
            "usage: stego-lab write|read|selection|code|admit|help …".to_owned(),
        )),
    }
}

fn read_cover(path: &str) -> Result<Cover, Failure> {
    let bytes = std::fs::read(path).map_err(|e| Failure::File(path.to_owned(), e))?;
    Ok(Cover::new(bytes)?)
}

fn save(path: &str, bytes: &[u8]) -> Result<(), Failure> {
    std::fs::write(path, bytes).map_err(|e| Failure::File(path.to_owned(), e))
}

/// The settings of a profile, `MODE/RULE/MODEL[,KEY=VALUE…]` as stego-core reads it; the planned
/// rate is the command's RATE, so a profile names none.
fn profile(text: &str) -> Result<Settings, Failure> {
    // Any rate key, even the default's: the measurement's rate is RATE alone.
    if text
        .split(',')
        .any(|pair| pair == "rate" || pair.starts_with("rate="))
    {
        return Err(Failure::Usage(format!(
            "profile {text:?} names a rate; give it as RATE"
        )));
    }
    Settings::from_profile(text).map_err(|error| match error {
        StegoError::Profile => Failure::Usage(format!(
            "profile {text:?} is not MODE/RULE/MODEL[,KEY=VALUE…] with a known mode, rule and model, or names a rule its mode does not use"
        )),
        other => Failure::Refused(other),
    })
}

fn number_arg<T: std::str::FromStr>(name: &str, text: &str) -> Result<T, Failure> {
    text.parse()
        .map_err(|_| Failure::Usage(format!("{name} {text:?} is not a number")))
}

fn plan(profile_text: &str, rate: &str, share: &str, seed: &str) -> Result<Plan, Failure> {
    Ok(Plan {
        settings: profile(profile_text)?,
        rate: number_arg("RATE", rate)?,
        share: number_arg("SHARE", share)?,
        seed: number_arg("SEED", seed)?,
    })
}

fn command_write(args: &[String]) -> Result<ExitCode, Failure> {
    let [
        cover,
        profile_text,
        rate,
        share,
        seed,
        out_jpeg,
        out_changes,
        out_pmap,
    ] = args
    else {
        return Err(Failure::Usage(help::usage("write")));
    };
    let plan = plan(profile_text, rate, share, seed)?;
    let cover = read_cover(cover)?;
    let started = Instant::now();
    let measured = write(&cover, &plan)?;
    let seconds = started.elapsed().as_secs_f64();
    save(out_jpeg, &measured.file)?;
    save(out_changes, &change_file(&measured))?;
    save(out_pmap, &floats(&measured.expected_per_block))?;
    println!("{}", report(&measured, &plan, profile_text, seconds));
    Ok(ExitCode::SUCCESS)
}

fn command_read(args: &[String]) -> Result<ExitCode, Failure> {
    let [
        stego,
        profile_text,
        rate,
        share,
        seed,
        secret_bytes,
        decoy_bytes,
    ] = args
    else {
        return Err(Failure::Usage(help::usage("read")));
    };
    let plan = plan(profile_text, rate, share, seed)?;
    let decoy = match decoy_bytes.as_str() {
        "-" => None,
        text => Some(number_arg("DECOY_BYTES", text)?),
    };
    let recovered = read_back(
        &read_cover(stego)?,
        &plan,
        number_arg("SECRET_BYTES", secret_bytes)?,
        decoy,
    )?;
    println!(
        "{}",
        Object::default()
            .raw("recovered", if recovered { "true" } else { "false" })
            .finish()
    );
    Ok(if recovered {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(4)
    })
}

fn command_selection(args: &[String]) -> Result<ExitCode, Failure> {
    let [cover, profile_text, rate, out_beta] = args else {
        return Err(Failure::Usage(help::usage("selection")));
    };
    let settings = profile(profile_text)?;
    let rate: f64 = number_arg("RATE", rate)?;
    let beta = selection_channel(&read_cover(cover)?, &settings, rate)?;
    save(out_beta, &floats(&beta))?;
    let expected: f64 = beta.iter().map(|&p| f64::from(p)).sum();
    println!(
        "{}",
        Object::default()
            .text("profile", profile_text)
            .num("rate", rate)
            .num("expected_changes", expected)
            .int("protocol", PROTOCOL)
            .int("coefficients", beta.len() as i128)
            .finish()
    );
    Ok(ExitCode::SUCCESS)
}

/// One record coded again by each trellis code named, against the optimal simulator.
fn command_code(args: &[String]) -> Result<ExitCode, Failure> {
    let [cover, profile_text, rate, seed, codes @ ..] = args else {
        return Err(Failure::Usage(help::usage("code")));
    };
    let codes = codes
        .iter()
        .map(|text| trellis_code(text))
        .collect::<Result<Vec<_>, _>>()?;
    if codes.is_empty() {
        return Err(Failure::Usage(help::usage("code")));
    }
    let plan = plan(profile_text, rate, "0", seed)?;
    let cover = read_cover(cover)?;
    let bench = CodeBench::new(&cover, &plan)?;
    // A code whose message does not read back, or the product's code that did not write the file,
    // is a fault of the measurement, which the exit code tells.
    let mut faulty = false;
    let trials: Vec<String> = codes
        .iter()
        .map(|&(height, segment)| {
            let line = Object::default().int("height", height as i128).text(
                "segment",
                &if segment == WHOLE_LAYER {
                    "whole".to_owned()
                } else {
                    segment.to_string()
                },
            );
            let started = Instant::now();
            match bench.run(height, segment, 1) {
                Err(error) => line.text("error", &error.to_string()),
                Ok(trial) => {
                    let seconds = started.elapsed().as_secs_f64();
                    let product = (height, segment) == (HEIGHT, SEGMENT_BITS);
                    faulty |= !trial.read_back || (product && !trial.as_written);
                    line.int("changes", trial.changes as i128)
                        .num("distortion", trial.distortion)
                        .raw("read_back", &trial.read_back.to_string())
                        .raw("as_written", &trial.as_written.to_string())
                        .num("seconds", seconds)
                }
            }
            .finish()
        })
        .collect();
    let (expected_changes, expected_distortion) = bench.expected();
    println!(
        "{}",
        Object::default()
            .text("profile", profile_text)
            .num("rate", plan.rate)
            .int("seed", plan.seed)
            .int("protocol", PROTOCOL)
            .int("nonzero_ac", bench.nonzero_ac() as i128)
            .int("bits", bench.bits() as i128)
            .int("sites", bench.sites() as i128)
            .num("lambda", bench.lambda())
            .num("expected_changes", expected_changes)
            .num("expected_distortion", expected_distortion)
            .raw("codes", &format!("[{}]", trials.join(",")))
            .finish()
    );
    Ok(if faulty {
        ExitCode::from(4)
    } else {
        ExitCode::SUCCESS
    })
}

/// The height and segment of `HEIGHT/SEGMENT`.
fn trellis_code(text: &str) -> Result<(usize, usize), Failure> {
    let (height, segment) = text
        .split_once('/')
        .ok_or_else(|| Failure::Usage(format!("code {text:?} is not HEIGHT/SEGMENT")))?;
    let segment = if segment == "whole" {
        WHOLE_LAYER
    } else {
        number_arg("SEGMENT", segment)?
    };
    Ok((number_arg("HEIGHT", height)?, segment))
}

/// One line per file: taken or refused, and what it holds besides the main image.
fn command_admit(files: &[String]) -> Result<ExitCode, Failure> {
    if files.is_empty() {
        return Err(Failure::Usage(help::usage("admit")));
    }
    for file in files {
        println!("{}", admitted(file, std::fs::read(file)));
    }
    Ok(ExitCode::SUCCESS)
}

/// The line of `file`, whose bytes are `read`.
fn admitted(file: &str, read: std::io::Result<Vec<u8>>) -> String {
    let line = Object::default().text("file", file);
    let line = match read {
        Err(error) => line.text("unreadable", &error.to_string()),
        Ok(bytes) => match Cover::new(bytes) {
            Err(error) => line.text("refused", &format!("{error:?}")),
            Ok(cover) => {
                let info = cover.info();
                let writable = cover
                    .writable()
                    .map_or_else(|e| format!("{e:?}"), |()| "yes".to_owned());
                // What the default settings do: keep the length, and whether data is kept as found.
                let notices = cover.notices(&Settings::default());
                // A photo they refuse has no notices: the flags below say nothing of it.
                let refused = notices
                    .is_empty()
                    .then(|| inspect(cover.bytes()).usable.err())
                    .flatten();
                let flag = |notice: Notice| {
                    if notices.contains(&notice) {
                        "yes"
                    } else {
                        "no"
                    }
                };
                line.int("extra_images", info.extra_images as i128)
                    .text("after_image", &format!("{:?}", info.after_image))
                    .int("file_bytes", info.file_bytes as i128)
                    .text("writable", &writable)
                    .text(
                        "writable_by_default",
                        &refused.map_or_else(|| "yes".to_owned(), |e| format!("{e:?}")),
                    )
                    .text(
                        "notices_apply",
                        if notices.is_empty() { "no" } else { "yes" },
                    )
                    .text("length_kept", flag(Notice::SameLength))
                    .text("as_found", flag(Notice::KeptAsFound))
                    .text("suspect_record", flag(Notice::SuspectRecord))
                    .text(
                        "camera_memory",
                        if info.camera_memory { "yes" } else { "no" },
                    )
                    // From the photo itself: a refusal shows no notices.
                    .text(
                        "raw_reason",
                        &cover
                            .raw_reason()
                            .map_or_else(|| "none".to_owned(), |r| format!("{r:?}")),
                    )
            }
        },
    };
    line.finish()
}

/// The changes as `u64` count, then for each `u32` block row, `u32` block column, `u8` position in
/// natural order and `i8` change, all little-endian.
fn change_file(measured: &Measurement) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + measured.changes.len() * 10);
    out.extend((measured.changes.len() as u64).to_le_bytes());
    for &(row, column, position, delta) in &measured.changes {
        // Block rows and columns of a JPEG fit 16 bits.
        out.extend((row as u32).to_le_bytes());
        out.extend((column as u32).to_le_bytes());
        out.push(position);
        out.extend(delta.to_le_bytes());
    }
    out
}

/// `f32` values, little-endian.
fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn record_json(r: &RecordStats) -> String {
    Object::default()
        .text("coder", r.coder)
        .int("bits", r.bits as i128)
        .raw("layer_bits", &numbers(&r.layer_bits, |b| b.to_string()))
        .int("sites", r.sites as i128)
        .int("one_way", r.one_way as i128)
        .int("wet", r.wet as i128)
        .int("changes", r.changes as i128)
        .raw("free", &r.free.map_or("null".to_owned(), |f| f.to_string()))
        .num("distortion", r.distortion)
        .num("lambda", r.lambda)
        .num("expected_changes", r.expected_changes)
        .num("expected_distortion", r.expected_distortion)
        .raw("balance", &numbers(&r.balance, number))
        .int("kept_round", r.kept_round as i128)
        .finish()
}

fn report(measured: &Measurement, plan: &Plan, profile_text: &str, seconds: f64) -> String {
    let settings = &plan.settings;
    let records: Vec<String> = measured.records.iter().map(record_json).collect();
    let mut flows = Object::default();
    for (b, row) in measured.flows.iter().enumerate() {
        flows = flows.raw(&format!("b{b}{}", b + 1), &numbers(row, |v| v.to_string()));
    }
    let bits: usize = measured.records.iter().map(|r| r.bits).sum();
    Object::default()
        .text("payload", &format!("rate:{}", plan.rate))
        .int("seed", plan.seed)
        .text("profile", profile_text)
        .text("mode", settings.mode.short_name())
        .text("rule", measured.rule.name())
        .text("model", settings.cost_model.short_name())
        .text("tuning", &settings.tuning.to_string())
        .num("share", plan.share)
        .int("sites", measured.sites as i128)
        .int("nonzero_ac", measured.nonzero_ac as i128)
        .raw(
            "full_blocks",
            &numbers(&[measured.full_blocks.0, measured.full_blocks.1], |v| {
                v.to_string()
            }),
        )
        .int("bits", bits as i128)
        .num("rate_coded", coded_rate(bits, measured.nonzero_ac))
        .int("changes", measured.changes.len() as i128)
        .text(
            "length_kept",
            if measured.length_kept { "yes" } else { "no" },
        )
        .int("chroma_changes", measured.chroma_changes as i128)
        .int("secret_bytes", measured.secret_bytes as i128)
        .raw(
            "decoy_bytes",
            &measured
                .decoy_bytes
                .map_or("null".to_owned(), |d| d.to_string()),
        )
        .raw("records", &format!("[{}]", records.join(",")))
        .raw("flows", &flows.finish())
        .raw("delta", &numbers(&measured.delta, |v| v.to_string()))
        .num("shift", measured.shift)
        .raw(
            "read_back",
            if measured.read_back { "true" } else { "false" },
        )
        .int("file_bytes", measured.file.len() as i128)
        .num("seconds", seconds)
        .raw("version", &string(env!("CARGO_PKG_VERSION")))
        .int("protocol", PROTOCOL)
        .finish()
}

/// The coded bits per non-zero AC coefficient; without any there is no rate, and the quotient is
/// no finite number, which the line gives as `null`.
fn coded_rate(bits: usize, nonzero_ac: usize) -> f64 {
    bits as f64 / nonzero_ac as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use stego_core::{CostModel, Mode, SiteRule};

    #[test]
    fn the_admission_line_tells_a_refusal_from_a_photo_without_notices() {
        let photo = include_bytes!("../../tests/data/progressive.jpg");
        let line = |bytes: &[u8]| admitted("a.jpg", Ok(bytes.to_vec()));
        let taken = line(photo);
        let has = |line: &str, field: &str| assert!(line.contains(field), "{field}: {line}");
        for field in [
            r#""writable":"yes""#,
            r#""writable_by_default":"yes""#,
            r#""notices_apply":"yes""#,
            r#""length_kept":"no""#,
        ] {
            has(&taken, field);
        }
        // Unknown data after the image: a new length is refused for it, and a progressive photo
        // cannot keep its own, which the default settings ask for.
        let refused = line(&[&photo[..], b"data of a kind not known"].concat());
        for field in [
            r#""writable":"Layout""#,
            r#""writable_by_default":"LengthNotKept""#,
            r#""notices_apply":"no""#,
            r#""after_image":"AsFound""#,
        ] {
            has(&refused, field);
        }
        // With a sequential photo the same data keeps the length.
        let kept = [
            &include_bytes!("../../tests/data/three-scans.jpg")[..],
            b"data",
        ]
        .concat();
        for field in [
            r#""writable":"Layout""#,
            r#""writable_by_default":"yes""#,
            r#""length_kept":"yes""#,
            r#""as_found":"yes""#,
        ] {
            has(&line(&kept), field);
        }
        has(&line(b"text"), r#""refused":"Jpeg""#);
        let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
        has(&admitted("b.jpg", Err(missing)), r#""unreadable":"#);
    }

    #[test]
    fn each_failure_has_its_text_and_exit_code() {
        let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
        for (failure, text, code) in [
            (
                Failure::File("a.jpg".to_owned(), missing),
                "a.jpg: no such file",
                1,
            ),
            (
                Failure::Usage("RATE \"x\" is not a number".to_owned()),
                "RATE \"x\" is not a number",
                2,
            ),
            (
                Failure::from(StegoError::Stopped),
                "the job was stopped; nothing was saved",
                3,
            ),
        ] {
            let error: &dyn std::error::Error = &failure;
            assert_eq!((error.to_string().as_str(), failure.code()), (text, code));
        }
    }

    #[test]
    fn a_photo_without_coefficients_has_a_null_rate() {
        let line = |bits, nonzero_ac| {
            Object::default()
                .num("rate_coded", coded_rate(bits, nonzero_ac))
                .finish()
        };
        assert_eq!(line(832, 0), r#"{"rate_coded":null}"#);
        assert_eq!(line(0, 0), r#"{"rate_coded":null}"#);
        assert_eq!(line(832, 1), r#"{"rate_coded":832}"#);
        assert_eq!(line(832, 3_328), r#"{"rate_coded":0.25}"#);
    }

    #[test]
    fn a_profile_names_mode_rule_model_and_tuning() {
        let settings =
            profile("nested/ones10/jmipod,mul12=1.5,loop=8").unwrap_or_else(|_| panic!());
        assert_eq!(settings.mode, Mode::Nested);
        assert_eq!(settings.site_rule, SiteRule::Ones10);
        assert_eq!(settings.cost_model, CostModel::JMiPod);
        assert_eq!(settings.tuning.to_string(), "mul12=1.5,loop=8");
        for bad in [
            "standard/grow1",
            "standard/grow1/juniward/x",
            "standard/grow2/juniward",
            "x/grow1/juniward",
            "standard/grow1/juniward,loop=99",
            "standard/grow1/juniward,rate=0.1",
            "standard/grow1/juniward,rate=0.05",
            "decoy/frozen1/juniward",
        ] {
            assert!(profile(bad).is_err(), "{bad}");
        }
    }
}
