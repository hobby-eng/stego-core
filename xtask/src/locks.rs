//! The three lock files of the repository, each of a workspace of its own, against one another:
//! the library is tested in one, run in Node in another and fuzzed in the third, and the results
//! speak of one another only when all three build it with the same crates.

use std::collections::BTreeMap;
use std::path::Path;

/// The lock files, relative to the repository's root.
const LOCK_FILES: [&str; 3] = ["Cargo.lock", "wasm/Cargo.lock", "fuzz/Cargo.lock"];

/// One package of a lock file: its name, version and checksum, which only one from a registry has.
#[derive(Debug, PartialEq, Eq)]
struct Package {
    name: String,
    version: String,
    checksum: String,
}

/// Where each version of a package stands: by its name and compatible line, then by the version
/// and checksum.
type Found = BTreeMap<(String, String), BTreeMap<(String, String), Vec<&'static str>>>;

/// Fails when two lock files take different versions of a crate that Cargo holds compatible, or
/// different bytes of one version.
pub(crate) fn check(root: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    for file in LOCK_FILES {
        let path = root.join(file);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        files.push((file, text));
    }
    let differences = differences(&files)?;
    if differences.is_empty() {
        println!("{} agree", LOCK_FILES.join(", "));
        return Ok(());
    }
    Err(format!(
        "the lock files differ; bring them together with `cargo update --precise`:\n{}",
        differences.join("\n")
    ))
}

/// One line for each crate the files take in different versions.
fn differences(files: &[(&'static str, String)]) -> Result<Vec<String>, String> {
    let mut found = Found::new();
    for (file, text) in files {
        let packages = packages(text);
        if packages.is_empty() {
            return Err(format!("{file}: no package with a checksum in it"));
        }
        for package in packages {
            found
                .entry((package.name, line(&package.version).to_owned()))
                .or_default()
                .entry((package.version, package.checksum))
                .or_default()
                .push(file);
        }
    }
    Ok(found
        .into_iter()
        .filter(|(_, versions)| versions.len() > 1)
        .map(|((name, _), versions)| {
            let each: Vec<String> = versions
                .into_iter()
                .map(|((version, _), files)| format!("{version} in {}", files.join(" and ")))
                .collect();
            format!("  {name}: {}", each.join(", "))
        })
        .collect())
}

/// The packages of a lock file that come from a registry.
fn packages(text: &str) -> Vec<Package> {
    text.split("[[package]]")
        .skip(1)
        .filter_map(|block| {
            let value = |key: &str| {
                block.lines().find_map(|line| {
                    let quoted = line.strip_prefix(key)?.strip_prefix(" = \"")?;
                    quoted.strip_suffix('"').map(str::to_owned)
                })
            };
            Some(Package {
                name: value("name")?,
                version: value("version")?,
                checksum: value("checksum")?,
            })
        })
        .collect()
}

/// The part of `version` that compatible versions share: up to its first number that is not 0.
fn line(version: &str) -> &str {
    let numbers = version.split(['+', '-']).next().unwrap_or(version);
    let mut end = 0;
    for number in numbers.split('.') {
        end += number.len();
        if number != "0" {
            return &numbers[..end];
        }
        end += 1;
    }
    numbers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(packages: &[(&str, &str, &str)]) -> String {
        let mut text =
            "version = 4\n\n[[package]]\nname = \"ours\"\nversion = \"0.1.0\"\n".to_owned();
        for (name, version, checksum) in packages {
            text += &format!(
                "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\n\
                 source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
                 checksum = \"{checksum}\"\ndependencies = [\n \"other\",\n]\n"
            );
        }
        text
    }

    /// The lines of [`differences`] between two files.
    fn between(one: &[(&str, &str, &str)], two: &[(&str, &str, &str)]) -> Vec<String> {
        differences(&[("one", lock(one)), ("two", lock(two))]).unwrap_or_else(|error| vec![error])
    }

    #[test]
    fn compatible_versions_that_differ_are_named_with_their_files() {
        let one = [("ctutils", "0.4.2", "a"), ("memchr", "2.7.6", "b")];
        let two = [("ctutils", "0.4.9", "c"), ("memchr", "2.8.4", "d")];
        assert_eq!(
            between(&one, &two),
            [
                "  ctutils: 0.4.2 in one, 0.4.9 in two",
                "  memchr: 2.7.6 in one, 2.8.4 in two",
            ]
        );
        assert_eq!(between(&one, &one), [""; 0]);
    }

    #[test]
    fn versions_cargo_builds_side_by_side_are_no_difference() {
        let one = [("rand_core", "0.9.5", "a"), ("sha2", "0.10.9", "b")];
        let two = [("rand_core", "0.10.1", "c"), ("syn", "3.0.0", "d")];
        assert_eq!(between(&one, &two), [""; 0]);
    }

    #[test]
    fn one_version_of_two_checksums_is_a_difference() {
        let lines = between(&[("a", "1.0.0", "x")], &[("a", "1.0.0", "y")]);
        assert_eq!(lines, ["  a: 1.0.0 in one, 1.0.0 in two"]);
    }

    #[test]
    fn a_file_without_packages_is_not_taken_for_an_agreement() {
        assert_eq!(
            between(&[("a", "1.0.0", "x")], &[]),
            ["two: no package with a checksum in it"]
        );
    }

    #[test]
    fn a_compatible_line_ends_at_the_first_number_that_is_not_zero() {
        let lines = ["1.2.3", "0.4.9", "0.0.7", "2.0.0-rc.1", "0.6.0+spec"].map(line);
        assert_eq!(lines, ["1", "0.4", "0.0.7", "2", "0.6"]);
    }
}
