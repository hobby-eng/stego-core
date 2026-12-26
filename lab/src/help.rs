//! The tool's help: every command with its arguments, what it prints and how it exits. `stego-lab
//! help` prints it, a wrong command line names the command's usage line from it, and the crate's
//! docs/API.md is built from its output (`cargo xtask api`).

/// One command of the tool.
pub struct Command {
    /// The command's name, the first argument.
    pub name: &'static str,
    /// Its arguments, as the usage line names them.
    pub arguments: &'static str,
    /// What it does and prints.
    pub text: &'static str,
}

/// Every command, in the order `help` shows them.
pub const COMMANDS: [Command; 5] = [
    Command {
        name: "write",
        arguments: "COVER PROFILE RATE SHARE SEED OUT_JPEG OUT_CHANGES OUT_PMAP",
        text: "Hides synthetic messages at the planned rate, saves the new photo, its change list and \
its expected changes per block, and prints one JSON line: the plan (payload, seed, profile, mode, \
rule, model, tuning, share), the photo (sites, nonzero_ac, full_blocks as rows and columns), the \
result (bits, rate_coded: bits per non-zero AC coefficient, null in a photo without any, changes, \
secret_bytes, decoy_bytes or null, read_back, file_bytes, \
length_kept: yes when the new file came out at the photo's exact length, chroma_changes: chroma \
AC coefficients moved to keep it, which changes and the change list leave out, seconds, version, protocol: the rules of the records' sizes), each record's coder statistics in records \
(coder, bits, layer_bits, sites, one_way, wet, changes, free, distortion, lambda, \
expected_changes, expected_distortion, balance, kept_round), and the shift of the coefficient \
counts (flows, delta, shift). The change list holds the luminance coefficients the records \
changed: a u64 count, then for each change a u32 block row, u32 block column, u8 natural-order position and i8 change; the expected changes are an f32 \
per full block, row by row.",
    },
    Command {
        name: "read",
        arguments: "STEGO PROFILE RATE SHARE SEED SECRET_BYTES DECOY_BYTES|-",
        text: "Reads a saved photo back with the real reader and prints {\"recovered\":true|false}; \
SECRET_BYTES and DECOY_BYTES are write's secret_bytes and decoy_bytes, - for none; a size of \
0, or with a SHARE above 0 a message left out, never reads as recovered. Exits with 4 when the messages do not read \
back.",
    },
    Command {
        name: "selection",
        arguments: "COVER PROFILE RATE OUT_BETA",
        text: "Saves the steganalyst's selection channel, an f32 change probability for each \
coefficient of the full blocks (block by block, row by row, 64 in natural order in each), and \
prints profile, rate, expected_changes, protocol and coefficients.",
    },
    Command {
        name: "code",
        arguments: "COVER PROFILE RATE SEED HEIGHT/SEGMENT…",
        text: "Writes the lone record of a standard or decoy profile in memory, codes its message \
again on the same sites at the same prices with each trellis code named (a height from 1 to 16; a \
segment in message bits, or whole for one trellis per layer), saves nothing, and prints one JSON \
line: profile, rate, seed, protocol, nonzero_ac, bits, sites, lambda, the optimal simulator's \
expected_changes and expected_distortion at the coder's prices, and in codes for each code its \
height, segment, changes, distortion, read_back, as_written (true when it changed what the \
written file changed, as the product's 10/1024 must) and seconds on one thread, or its error. \
Exits with 4 when a message does not read back or 10/1024 does not come out as written.",
    },
    Command {
        name: "admit",
        arguments: "FILE…",
        text: "Prints one JSON line per file: file, then unreadable with the reason, or refused \
with the error's name, or extra_images, after_image, file_bytes, writable (yes; Layout when only \
a record that keeps the length goes in; Metadata when Apple's table of restart places has a form \
not known; Signed for the camera's own image authentication; Video for one that XMP declares \
behind a fault or in a photo kept as found), writable_by_default (yes, or why the default settings refuse the photo), \
notices_apply (no when they do: length_kept, as_found and suspect_record then say nothing), \
length_kept, as_found, suspect_record, raw_reason and camera_memory. An unreadable or refused file is reported in its \
line and the command still exits with 0.",
    },
];

/// What every command shares: the arguments' forms and the exit codes.
const NOTES: &str = "PROFILE is MODE/RULE/MODEL[,KEY=VALUE…]: a mode (standard, decoy, nested, \
separate), a site rule (frozen1, grow1, keep2, full, hfz6, hfz8, hfz10, shrink1, ones10), a cost \
model (juniward, jmipod, jcrfw, uerd) and the cost tuning (mul0, mul12, mul21, comp, loop, sigma), \
with length= for the file's length and without rate=. The decoy mode writes under grow1 alone. \
RATE is the coded bits per non-zero AC coefficient; SHARE the secret's share in a mode with two \
messages, 0 for one. In the decoy and nested modes a SHARE of 0 writes the decoy alone, with the \
keys and framing it has beside a secret. SEED makes every key and coin again. Files are \
little-endian.

Exit codes: 0 done; 1 a file cannot be read or written; 2 a wrong command line; 3 stego-core \
refused the job or its cost tuning, after printing {\"error\":…}; 4 read's or code's check \
failed. stego-lab --version prints the version.";

/// The usage line of `name`.
pub fn usage(name: &str) -> String {
    COMMANDS
        .iter()
        .find(|command| command.name == name)
        .map_or_else(
            || "usage: stego-lab help".to_owned(),
            |command| format!("usage: stego-lab {} {}", command.name, command.arguments),
        )
}

/// The whole help: each command's usage line and text, then the shared notes.
pub fn text() -> String {
    let mut out = String::from("stego-lab: the detectability measurements' writer.\n\n");
    for command in &COMMANDS {
        out.push_str(&format!(
            "stego-lab {} {}\n{}\n\n",
            command.name,
            command.arguments,
            wrap(command.text, 4)
        ));
    }
    for paragraph in NOTES.split("\n\n") {
        out.push_str(&wrap(paragraph, 0));
        out.push_str("\n\n");
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

/// `text` wrapped at 96 columns, each line indented by `indent` spaces.
fn wrap(text: &str, indent: usize) -> String {
    let pad = " ".repeat(indent);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && indent + line.len() + 1 + word.len() > 96 {
            lines.push(format!("{pad}{line}"));
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(format!("{pad}{line}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, text, usage};

    #[test]
    fn every_command_has_its_usage_line_and_text() {
        let help = text();
        for command in &COMMANDS {
            assert!(help.contains(&usage(command.name)["usage: ".len()..]));
        }
        assert!(help.lines().all(|line| line.chars().count() <= 96));
    }
}
